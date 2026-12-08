package dev.linsheng.muster.app.input

// The keyboard's wide layout follows a MacBook (US ANSI): the same keys in
// the same rows with the same relative widths, so every row spans 14.5 key
// units and the columns line up. An edit row above the F-keys holds the
// clipboard, the page keys and the arrows. Pure data, so the tests check it.

enum class MacKeyKind {
    /** Types its letter; the cap shows it in upper case, as a MacBook's does. */
    LETTER,
    /** Types `bottom`, or `top` with Shift. */
    SYMBOL,
    /** Escape and F1–F12: a centred label. */
    NAMED,
    /** Modifiers, editing keys and the space bar: small corner legends. */
    ACTION,
    /** The row above the F-keys: the clipboard, Home/End/Page Up/Page Down and the arrows. */
    EDIT,
    /** Space between groups of keys in the edit row. */
    GAP,
}

/**
 * One key: the letter, the unshifted character, or the action's name; its
 * width in key units; its legends; `end` puts the legends on the right edge
 * (keys right of the letters, and left-hand modifiers by the space bar).
 */
data class MacKey(val id: String, val kind: MacKeyKind, val weight: Double, val top: String, val bottom: String, val end: Boolean)

const val MAC_ROW_UNITS = 14.5

private fun letters(text: String): List<MacKey> = text.map { MacKey(it.toString(), MacKeyKind.LETTER, 1.0, "", it.toString(), false) }

/** Pairs of unshifted then shifted characters. */
private fun symbols(pairs: String): List<MacKey> =
    (0 until pairs.length - 1 step 2).map { MacKey(pairs[it].toString(), MacKeyKind.SYMBOL, 1.0, pairs[it + 1].toString(), pairs[it].toString(), false) }

private fun action(id: String, weight: Double, top: String, bottom: String, end: Boolean) = MacKey(id, MacKeyKind.ACTION, weight, top, bottom, end)

private fun edit(id: String, weight: Double, label: String) = MacKey(id, MacKeyKind.EDIT, weight, "", label, false)
private fun gap() = MacKey("gap", MacKeyKind.GAP, 0.25, "", "", false)

/**
 * Above the F-keys, for editing and moving without a touchpad: copy and
 * paste, then Home, End, Page Up and Page Down, then the four arrows, which
 * are the widest keys of the row.
 */
val MAC_EDIT_ROW: List<MacKey> = listOf(
    edit("copy", 1.5, "copy"), edit("paste", 1.5, "paste"), gap(),
    edit("home", 1.25, "home"), edit("end", 1.25, "end"), edit("pageup", 1.25, "pg up"), edit("pagedown", 1.25, "pg dn"), gap(),
    edit("left", 1.5, "←"), edit("up", 1.5, "↑"), edit("down", 1.5, "↓"), edit("right", 1.5, "→"),
)

/** Esc and F1–F12; a MacBook's Touch ID slot is shared out among the F-keys. */
val MAC_FUNCTION_ROW: List<MacKey> = listOf(action("escape", 1.5, "", "esc", false)) +
    (1..12).map { MacKey("f$it", MacKeyKind.NAMED, 13.0 / 12.0, "", "F$it", false) }

val MAC_ROWS: List<List<MacKey>> = listOf(
    symbols("`~1!2@3#4$5%6^7&8*9(0)-_=+") + action("delete", 1.5, "", "delete", true),
    listOf(action("tab", 1.5, "", "tab", false)) + letters("qwertyuiop") + symbols("[{]}\\|"),
    listOf(action("caps", 1.75, "", "caps lock", false)) + letters("asdfghjkl") + symbols(";:'\"") +
        action("return", 1.75, "", "return", true),
    listOf(action("shift", 2.25, "⇧", "shift", false)) + letters("zxcvbnm") + symbols(",<.>/?") +
        action("shift", 2.25, "⇧", "shift", true),
    // The arrows moved to the edit row: the modifiers either side of the
    // space bar are wider and Control has a right-hand key, as on a desktop
    // keyboard.
    listOf(
        action("fn", 1.0, "fn", "", false),
        action("control", 1.25, "⌃", "control", true),
        action("option", 1.25, "⌥", "option", true),
        action("command", 1.5, "⌘", "command", true),
        action("space", 5.5, "", "", false),
        action("command", 1.5, "⌘", "command", false),
        action("option", 1.25, "⌥", "option", false),
        action("control", 1.25, "⌃", "control", false),
    ),
)

/** What the ASCII punctuation types in Chinese, as macOS Pinyin does. */
private val CHINESE = mapOf(
    "`" to "·", "~" to "～", "!" to "！", "$" to "￥", "^" to "……", "(" to "（", ")" to "）", "_" to "——",
    "[" to "【", "]" to "】", "{" to "「", "}" to "」", "\\" to "、", ";" to "；", ":" to "：",
    "," to "，", "." to "。", "<" to "《", ">" to "》", "?" to "？",
)

/** Chinese punctuation for one keyboard; quotation marks alternate between opening and closing. */
class ChinesePunctuation {
    private var single = false
    private var double = false

    fun map(char: String): String {
        if (char == "'") { single = !single; return if (single) "‘" else "’" }
        if (char == "\"") { double = !double; return if (double) "“" else "”" }
        return CHINESE[char] ?: char
    }
}
