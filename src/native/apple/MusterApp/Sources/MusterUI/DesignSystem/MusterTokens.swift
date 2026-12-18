// Muster's colour roles, spacing, radii and sizes for the menu bar panel and
// the pages built after it (menu-bar-ui §7, archived ADR 0437 §4). Values are literal
// sRGB in code, never an asset catalog: `swift test` has no catalog, so the
// tests read the same values the app draws. The table changes together with
// menu-bar-ui §7.1.
#if canImport(SwiftUI)
import Foundation
import MusterCore
import SwiftUI
#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

/// The four appearances every colour role defines.
public enum MusterAppearance: CaseIterable, Sendable {
    case light, dark, lightIncreasedContrast, darkIncreasedContrast

    public init(dark: Bool, increasedContrast: Bool) {
        switch (dark, increasedContrast) {
        case (false, false): self = .light
        case (true, false): self = .dark
        case (false, true): self = .lightIncreasedContrast
        case (true, true): self = .darkIncreasedContrast
        }
    }

    public var isDark: Bool { self == .dark || self == .darkIncreasedContrast }
}

/// One sRGB colour: 0xRRGGBB and an opacity.
public struct MusterSRGB: Hashable, Sendable {
    public let hex: UInt32
    public let alpha: Double

    public init(_ hex: UInt32, alpha: Double = 1) {
        self.hex = hex
        self.alpha = alpha
    }

    public var red: Double { Double((hex >> 16) & 0xFF) / 255 }
    public var green: Double { Double((hex >> 8) & 0xFF) / 255 }
    public var blue: Double { Double(hex & 0xFF) / 255 }

    /// WCAG 2.x relative luminance of the colour's own channels.
    public var luminance: Double {
        func linear(_ c: Double) -> Double { c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
        return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    /// This colour composited over an opaque `background`, rounded to 8 bits.
    public func over(_ background: MusterSRGB) -> MusterSRGB {
        func channel(_ shift: UInt32) -> UInt32 {
            let fg = Double((hex >> shift) & 0xFF), bg = Double((background.hex >> shift) & 0xFF)
            return UInt32((alpha * fg + (1 - alpha) * bg).rounded()) << shift
        }
        return MusterSRGB(channel(16) | channel(8) | channel(0))
    }

    /// The WCAG 2.x contrast ratio of two opaque colours, from 1 to 21.
    public static func contrast(_ a: MusterSRGB, _ b: MusterSRGB) -> Double {
        let (la, lb) = (a.luminance, b.luminance)
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }
}

/// A role's colour in each appearance.
public struct MusterColorValue: Hashable, Sendable {
    public let light: MusterSRGB
    public let dark: MusterSRGB
    public let lightIncreasedContrast: MusterSRGB
    public let darkIncreasedContrast: MusterSRGB

    /// Opaque values; Increase Contrast keeps the plain ones unless given.
    init(_ light: UInt32, _ dark: UInt32, ic lightIC: UInt32? = nil, _ darkIC: UInt32? = nil) {
        self.light = MusterSRGB(light)
        self.dark = MusterSRGB(dark)
        lightIncreasedContrast = MusterSRGB(lightIC ?? light)
        darkIncreasedContrast = MusterSRGB(darkIC ?? dark)
    }

    init(light: MusterSRGB, dark: MusterSRGB, lightIncreasedContrast: MusterSRGB, darkIncreasedContrast: MusterSRGB) {
        self.light = light
        self.dark = dark
        self.lightIncreasedContrast = lightIncreasedContrast
        self.darkIncreasedContrast = darkIncreasedContrast
    }

    public subscript(_ appearance: MusterAppearance) -> MusterSRGB {
        switch appearance {
        case .light: light
        case .dark: dark
        case .lightIncreasedContrast: lightIncreasedContrast
        case .darkIncreasedContrast: darkIncreasedContrast
        }
    }
}

/// Every colour the menu bar panel and the pages after it draw with.
public enum MusterColorRole: String, CaseIterable, Sendable {
    case panel, surface, wash, separator
    case textPrimary, textSecondary, textTertiary
    case accent, onAccent, accentWash
    case attention, danger, success, progress, neutral
    case attentionWash, dangerWash, successWash, progressWash
    case identity0, identity1, identity2, identity3, identity4, identity5
}

/// A foreground drawn on a background, with the contrast it must keep.
public struct MusterContrastPair: Hashable, Sendable {
    public let foreground: MusterColorRole
    public let background: MusterColorRole

    public init(_ foreground: MusterColorRole, on background: MusterColorRole) {
        self.foreground = foreground
        self.background = background
    }
}

public enum MusterTokens {
    /// The sRGB values of menu-bar-ui §7.1.
    public static func value(_ role: MusterColorRole) -> MusterColorValue {
        switch role {
        case .panel: MusterColorValue(0xF6F5F3, 0x1C1B1A)
        case .surface: MusterColorValue(0xFFFFFF, 0x2A2928)
        case .wash: MusterColorValue(0xEFEDEA, 0x33312F)
        case .separator: MusterColorValue(
            light: MusterSRGB(0x000000, alpha: 0.10), dark: MusterSRGB(0xFFFFFF, alpha: 0.12),
            lightIncreasedContrast: MusterSRGB(0x000000, alpha: 0.24),
            darkIncreasedContrast: MusterSRGB(0xFFFFFF, alpha: 0.28))
        case .textPrimary: MusterColorValue(0x1C1B1A, 0xF4F2EF)
        case .textSecondary: MusterColorValue(0x57534E, 0xBDB8B1, ic: 0x3F3B37, 0xD6D1CA)
        case .textTertiary: MusterColorValue(0x6B6660, 0xA29C94, ic: 0x4A4540, 0xC4BEB6)
        case .accent: MusterColorValue(0x965840, 0xD9967A, ic: 0x7A4430, 0xEBB39B)
        case .onAccent: MusterColorValue(0xFFFFFF, 0x1C1B1A)
        case .accentWash: MusterColorValue(0xF5EAE4, 0x3A2820)
        case .attention: MusterColorValue(0x9A4A00, 0xF5A54A, ic: 0x7A3A00, 0xFFC07A)
        case .danger: MusterColorValue(0xB3261E, 0xFF8A80, ic: 0x8F1D17, 0xFFADA6)
        case .success: MusterColorValue(0x1D6B33, 0x6CCB8A, ic: 0x155226, 0x8FE0A8)
        case .progress: MusterColorValue(0x1F5BB8, 0x8AB6FF, ic: 0x174A96, 0xADCBFF)
        case .neutral: MusterColorValue(0x5F5A54, 0xAAA49C, ic: 0x45403B, 0xC9C3BB)
        case .attentionWash: MusterColorValue(0xFBEFE3, 0x3A2A1A)
        case .dangerWash: MusterColorValue(0xFBE9E7, 0x3D1F1D)
        case .successWash: MusterColorValue(0xE6F4EA, 0x1C3324)
        case .progressWash: MusterColorValue(0xE8F0FC, 0x1D2A40)
        // Indigo, teal, plum, olive, slate and rose: a Mac's colour, never a
        // status, so none is orange, red, green, blue or the clay accent.
        case .identity0: MusterColorValue(0x3F4BA8, 0x9BA6FF)
        case .identity1: MusterColorValue(0x0B6B6B, 0x5CCFCF)
        case .identity2: MusterColorValue(0x7A3B82, 0xD59BE0)
        case .identity3: MusterColorValue(0x5A6620, 0xB9C76A)
        case .identity4: MusterColorValue(0x5B6573, 0xAEB8C6)
        case .identity5: MusterColorValue(0xA03A6A, 0xF28FBF)
        }
    }

    /// The role's colour, following the appearance it is drawn in.
    public static func color(_ role: MusterColorRole) -> Color {
        #if os(macOS)
        return Color(nsColor: nsColor(role))
        #elseif os(iOS)
        let value = Self.value(role)
        return Color(uiColor: UIColor { traits in
            let rgb = value[MusterAppearance(dark: traits.userInterfaceStyle == .dark,
                                             increasedContrast: traits.accessibilityContrast == .high)]
            return UIColor(red: rgb.red, green: rgb.green, blue: rgb.blue, alpha: rgb.alpha)
        })
        #else
        let rgb = Self.value(role).light
        return Color(.sRGB, red: rgb.red, green: rgb.green, blue: rgb.blue, opacity: rgb.alpha)
        #endif
    }

    #if os(macOS)
    /// The role's AppKit colour, resolved per drawing appearance.
    public static func nsColor(_ role: MusterColorRole) -> NSColor {
        let value = Self.value(role)
        return NSColor(name: NSColor.Name("muster.\(role.rawValue)")) { appearance in
            let rgb = value[MusterAppearance(appearance)]
            return NSColor(srgbRed: rgb.red, green: rgb.green, blue: rgb.blue, alpha: rgb.alpha)
        }
    }
    #endif

    /// A tone's foreground and, for a row that carries it, its wash. PLAIN
    /// rows have no wash.
    public static func tone(_ tone: Muster_App_Tone) -> (foreground: MusterColorRole, wash: MusterColorRole?) {
        switch tone {
        case .attention: (.attention, .attentionWash)
        case .failed: (.danger, .dangerWash)
        case .progress: (.progress, .progressWash)
        case .success: (.success, .successWash)
        case .plain, .UNRECOGNIZED: (.neutral, nil)
        }
    }

    /// A Rust tone's text colour, the same in the panel and on the Settings
    /// pages.
    public static func foreground(_ tone: Muster_App_Tone) -> Color {
        color(Self.tone(tone).foreground)
    }

    /// The identity role of a Mac's colour slot (`color_slot`).
    public static func identity(_ slot: UInt32) -> MusterColorRole {
        let roles: [MusterColorRole] = [.identity0, .identity1, .identity2, .identity3, .identity4, .identity5]
        return roles[Int(slot % UInt32(roles.count))]
    }

    /// How strongly a tile is tinted with its identity colour over `surface`.
    public static func tileFillOpacity(_ appearance: MusterAppearance) -> Double {
        appearance.isDark ? 0.16 : 0.14
    }

    /// A tile's fill: its identity colour over `surface`.
    public static func tileFill(slot: UInt32, _ appearance: MusterAppearance) -> MusterSRGB {
        let tint = value(identity(slot))[appearance]
        return MusterSRGB(tint.hex, alpha: tileFillOpacity(appearance)).over(value(.surface)[appearance])
    }

    /// The text pairs that keep 4.5:1 in every appearance (menu-bar-ui §7.2).
    /// `textTertiary` is allowed on `panel` and `surface` only.
    public static let textPairs: [MusterContrastPair] = {
        var pairs: [MusterContrastPair] = []
        for text in [MusterColorRole.textPrimary, .textSecondary] {
            for background in [MusterColorRole.panel, .surface, .wash, .accentWash,
                               .attentionWash, .dangerWash, .successWash, .progressWash] {
                pairs.append(MusterContrastPair(text, on: background))
            }
        }
        pairs += [MusterContrastPair(.textTertiary, on: .panel), MusterContrastPair(.textTertiary, on: .surface)]
        for background in [MusterColorRole.panel, .surface, .wash, .accentWash] {
            pairs.append(MusterContrastPair(.accent, on: background))
        }
        pairs.append(MusterContrastPair(.onAccent, on: .accent))
        for tone in [Muster_App_Tone.attention, .failed, .progress, .success] {
            let (foreground, wash) = Self.tone(tone)
            for background in [MusterColorRole.panel, .surface, .wash] + (wash.map { [$0] } ?? []) {
                pairs.append(MusterContrastPair(foreground, on: background))
            }
        }
        for background in [MusterColorRole.panel, .surface, .wash] {
            pairs.append(MusterContrastPair(.neutral, on: background))
        }
        return pairs
    }()

    /// Non-text pairs that keep 3:1: identity strokes on the mini map and
    /// canvas backgrounds.
    public static let nonTextPairs: [MusterContrastPair] = {
        let identities: [MusterColorRole] = [.identity0, .identity1, .identity2, .identity3, .identity4, .identity5]
        return identities.flatMap { identity in
            [MusterColorRole.wash, .surface, .panel].map { MusterContrastPair(identity, on: $0) }
        }
    }()
}

#if os(macOS)
extension MusterAppearance {
    /// The names `init(_:)` matches against. The two high-contrast names
    /// match only when Increase Contrast is on: they cannot make an
    /// NSAppearance of their own.
    static let appKitNames: [NSAppearance.Name] = [.aqua, .darkAqua, .accessibilityHighContrastAqua,
                                                   .accessibilityHighContrastDarkAqua]

    /// The closest of the four to an AppKit appearance.
    init(_ appearance: NSAppearance) {
        self.init(bestMatch: appearance.bestMatch(from: Self.appKitNames))
    }

    /// The appearance for `bestMatch(from: appKitNames)`; light when none
    /// matches.
    init(bestMatch name: NSAppearance.Name?) {
        switch name {
        case .darkAqua?: self = .dark
        case .accessibilityHighContrastAqua?: self = .lightIncreasedContrast
        case .accessibilityHighContrastDarkAqua?: self = .darkIncreasedContrast
        default: self = .light
        }
    }
}
#endif

/// Spacing in points (menu-bar-ui §7.3).
public enum MusterSpace {
    public static let xxs: CGFloat = 2
    public static let xs: CGFloat = 4
    public static let s: CGFloat = 6
    public static let m: CGFloat = 8
    public static let l: CGFloat = 12
    public static let xl: CGFloat = 16
    public static let xxl: CGFloat = 24
}

/// Corner radii in points.
public enum MusterRadius {
    public static let s: CGFloat = 4
    public static let m: CGFloat = 8
    public static let l: CGFloat = 12
}

/// Glyph and target sizes in points.
public enum MusterIcon {
    public static let glyphBox: CGFloat = 16
    public static let inline: CGFloat = 12
    public static let control: CGFloat = 13
    /// The status item's canvas.
    public static let menuBar: CGFloat = 18
    /// The smallest target of any control in the panel.
    public static let minHit: CGFloat = 24
    /// The pointer glyph on a 56 pt mini map tile.
    public static let mapPointer: CGFloat = 9
}
#endif
