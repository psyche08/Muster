// The keyboard's wide layout follows a MacBook (US ANSI): the same keys in
// the same rows with the same relative widths, so every row spans 14.5 key
// units and the columns line up. An edit row above the F-keys holds the
// clipboard, the page keys and the arrows. Pure data, so the tests check it.
import Foundation

public enum MacKeyKind: Equatable {
    /// Types its letter; the cap shows it in upper case, as a MacBook's does.
    case letter
    /// Types `bottom`, or `top` with Shift.
    case symbol
    /// Escape and F1–F12: a centred label.
    case named
    /// Modifiers, editing keys and the space bar: small corner legends.
    case action
    /// The row above the F-keys: the clipboard, Home/End/Page Up/Page Down
    /// and the arrows, each a centred symbol or short label.
    case edit
    /// Space between groups of keys in the edit row.
    case gap
}

public struct MacKey: Equatable {
    /// The letter, the unshifted character, or the action's name.
    public let id: String
    public let kind: MacKeyKind
    /// Width in key units.
    public let weight: Double
    public let top: String
    public let bottom: String
    /// Legends sit on the right edge: keys right of the letters, and left-hand modifiers by the space bar.
    public let end: Bool
}

public let macRowUnits = 14.5

private func key(_ id: String, _ kind: MacKeyKind, _ weight: Double, _ top: String, _ bottom: String, _ end: Bool) -> MacKey {
    MacKey(id: id, kind: kind, weight: weight, top: top, bottom: bottom, end: end)
}

private func letters(_ text: String) -> [MacKey] {
    text.map { key(String($0), .letter, 1, "", String($0), false) }
}

/// Pairs of unshifted then shifted characters.
private func symbols(_ pairs: String) -> [MacKey] {
    let chars = Array(pairs)
    return stride(from: 0, to: chars.count - 1, by: 2).map {
        key(String(chars[$0]), .symbol, 1, String(chars[$0 + 1]), String(chars[$0]), false)
    }
}

private func action(_ id: String, _ weight: Double, _ top: String, _ bottom: String, _ end: Bool) -> MacKey {
    key(id, .action, weight, top, bottom, end)
}

/// Above the F-keys, for editing and moving without a trackpad: copy and
/// paste, then Home, End, Page Up and Page Down, then the four arrows, which
/// are the widest keys of the row.
public let macEditRow: [MacKey] = [
    key("copy", .edit, 1.5, "", "copy", false),
    key("paste", .edit, 1.5, "", "paste", false),
    key("gap", .gap, 0.25, "", "", false),
    key("home", .edit, 1.25, "", "home", false),
    key("end", .edit, 1.25, "", "end", false),
    key("pageup", .edit, 1.25, "", "pg up", false),
    key("pagedown", .edit, 1.25, "", "pg dn", false),
    key("gap", .gap, 0.25, "", "", false),
    key("left", .edit, 1.5, "", "←", false),
    key("up", .edit, 1.5, "", "↑", false),
    key("down", .edit, 1.5, "", "↓", false),
    key("right", .edit, 1.5, "", "→", false),
]

/// Esc and F1–F12; a MacBook's Touch ID slot is shared out among the F-keys.
public let macFunctionRow: [MacKey] = [action("escape", 1.5, "", "esc", false)]
    + (1...12).map { key("f\($0)", .named, 13.0 / 12.0, "", "F\($0)", false) }

public let macRows: [[MacKey]] = [
    symbols("`~1!2@3#4$5%6^7&8*9(0)-_=+") + [action("delete", 1.5, "", "delete", true)],
    [action("tab", 1.5, "", "tab", false)] + letters("qwertyuiop") + symbols("[{]}\\|"),
    [action("caps", 1.75, "", "caps lock", false)] + letters("asdfghjkl") + symbols(";:'\"")
        + [action("return", 1.75, "", "return", true)],
    [action("shift", 2.25, "⇧", "shift", false)] + letters("zxcvbnm") + symbols(",<.>/?")
        + [action("shift", 2.25, "⇧", "shift", true)],
    // The arrows moved to the edit row: the modifiers either side of the
    // space bar are wider and Control has a right-hand key, as on a desktop
    // keyboard.
    [
        action("fn", 1, "fn", "", false),
        action("control", 1.25, "⌃", "control", true),
        action("option", 1.25, "⌥", "option", true),
        action("command", 1.5, "⌘", "command", true),
        action("space", 5.5, "", "", false),
        action("command", 1.5, "⌘", "command", false),
        action("option", 1.25, "⌥", "option", false),
        action("control", 1.25, "⌃", "control", false),
    ],
]

/// What the ASCII punctuation types in Chinese, as macOS Pinyin does.
private let chinesePunctuation: [String: String] = [
    "`": "·", "~": "～", "!": "！", "$": "￥", "^": "……", "(": "（", ")": "）", "_": "——",
    "[": "【", "]": "】", "{": "「", "}": "」", "\\": "、", ";": "；", ":": "：",
    ",": "，", ".": "。", "<": "《", ">": "》", "?": "？",
]

/// Chinese punctuation for one keyboard; quotation marks alternate between opening and closing.
public final class ChinesePunctuation {
    private var single = false
    private var double = false

    public init() {}

    public func map(_ char: String) -> String {
        if char == "'" { single.toggle(); return single ? "‘" : "’" }
        if char == "\"" { double.toggle(); return double ? "“" : "”" }
        return chinesePunctuation[char] ?? char
    }
}
