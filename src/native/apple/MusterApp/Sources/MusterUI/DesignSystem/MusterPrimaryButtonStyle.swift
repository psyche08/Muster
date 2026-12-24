// The PRIMARY action's button (menu-bar-ui §7.5, archived ADR 0437 §4): the label in
// `onAccent` on an `accent` fill in all four appearances. Not
// `.borderedProminent`, whose system label and inactive-window rendering
// ignore the tokens. Pressed and disabled keep the same pair at a lower
// opacity of the whole button, so the contrast pair never changes.
#if canImport(SwiftUI)
import MusterCore
import SwiftUI

public struct MusterPrimaryButtonStyle: ButtonStyle {
    /// The label and fill roles, for tests: a pair in `textPairs`.
    public static let pair = MusterContrastPair(.onAccent, on: .accent)

    @Environment(\.isEnabled) private var isEnabled

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .chatFont(.control)
            .foregroundStyle(MusterTokens.color(Self.pair.foreground))
            .padding(.horizontal, MusterSpace.m + MusterSpace.xxs)
            .frame(minHeight: MusterIcon.minHit - 2)
            .background(MusterTokens.color(Self.pair.background),
                        in: RoundedRectangle(cornerRadius: MusterRadius.s + 2, style: .continuous))
            .opacity(isEnabled ? (configuration.isPressed ? 0.8 : 1) : 0.45)
            .contentShape(Rectangle())
    }
}

/// How a PanelAction's button is styled: only by its role, never by its id
/// or label (menu-bar-ui §8).
public enum PanelActionStyle: Equatable, Sendable {
    /// `MusterPrimaryButtonStyle`.
    case primary
    /// `.bordered`.
    case secondary
    /// `.bordered` with `danger` text.
    case destructive

    public init(_ role: Muster_App_ActionRole) {
        switch role {
        case .primary: self = .primary
        case .destructive: self = .destructive
        case .secondary, .UNRECOGNIZED: self = .secondary
        }
    }

    /// The label's colour role and the fill it sits on: every pair is in
    /// `MusterTokens.textPairs`.
    public var pair: MusterContrastPair {
        switch self {
        case .primary: MusterPrimaryButtonStyle.pair
        case .secondary: MusterContrastPair(.textPrimary, on: .panel)
        case .destructive: MusterContrastPair(.danger, on: .panel)
        }
    }
}
#endif
