// The keyboard's wide layout follows a MacBook (US ANSI): the same keys in
// the same rows with the same relative widths, so every row spans 14.5 key
// units and the columns line up. An edit row above the F-keys holds the
// clipboard, the page keys and the arrows. Pure data, so the host tests
// check it.

export enum KeyKind {
  /** Types its letter; the cap shows it in upper case, as a MacBook's does. */
  Letter,
  /** Types `bottom`, or `top` with Shift. */
  Symbol,
  /** Escape and F1–F12: a centred label. */
  Named,
  /** Modifiers, editing keys and the space bar: small corner legends. */
  Action,
  /** The row above the F-keys: the clipboard, Home/End/Page Up/Page Down
   *  and the arrows, each a centred symbol or short label. */
  Edit,
  /** Space between groups of keys in the edit row. */
  Gap,
}

export class MacKey {
  /** The letter, the unshifted character, or the action's name. */
  id: string = '';
  kind: KeyKind = KeyKind.Action;
  /** Width in key units. */
  weight: number = 1;
  top: string = '';
  bottom: string = '';
  /** Legends sit on the right edge: keys right of the letters, and left-hand modifiers by the space bar. */
  end: boolean = false;
}

export const ROW_UNITS = 14.5;

function key(id: string, kind: KeyKind, weight: number, top: string, bottom: string, end: boolean): MacKey {
  const k = new MacKey();
  k.id = id;
  k.kind = kind;
  k.weight = weight;
  k.top = top;
  k.bottom = bottom;
  k.end = end;
  return k;
}

function letters(text: string): MacKey[] {
  return Array.from(text).map((c: string): MacKey => key(c, KeyKind.Letter, 1, '', c, false));
}

/** Pairs of unshifted then shifted characters. */
function symbols(pairs: string): MacKey[] {
  const out: MacKey[] = [];
  const chars = Array.from(pairs);
  for (let i = 0; i + 1 < chars.length; i += 2) out.push(key(chars[i], KeyKind.Symbol, 1, chars[i + 1], chars[i], false));
  return out;
}

function action(id: string, weight: number, top: string, bottom: string, end: boolean): MacKey {
  return key(id, KeyKind.Action, weight, top, bottom, end);
}

/**
 * Above the F-keys, for editing and moving without a trackpad: copy and
 * paste, then Home, End, Page Up and Page Down, then the four arrows, which
 * are the widest keys of the row.
 */
export const EDIT_ROW: MacKey[] = [
  key('copy', KeyKind.Edit, 1.5, '', 'copy', false), // i18n: id; Keyboard.ets shows keyboard_copy_cap
  key('paste', KeyKind.Edit, 1.5, '', 'paste', false), // i18n: id; Keyboard.ets shows keyboard_paste_cap
  key('gap', KeyKind.Gap, 0.25, '', '', false),
  key('home', KeyKind.Edit, 1.25, '', 'home', false), // i18n: MacBook key-cap legend
  key('end', KeyKind.Edit, 1.25, '', 'end', false), // i18n: MacBook key-cap legend
  key('pageup', KeyKind.Edit, 1.25, '', 'pg up', false), // i18n: MacBook key-cap legend
  key('pagedown', KeyKind.Edit, 1.25, '', 'pg dn', false), // i18n: MacBook key-cap legend
  key('gap', KeyKind.Gap, 0.25, '', '', false),
  key('left', KeyKind.Edit, 1.5, '', '←', false),
  key('up', KeyKind.Edit, 1.5, '', '↑', false),
  key('down', KeyKind.Edit, 1.5, '', '↓', false),
  key('right', KeyKind.Edit, 1.5, '', '→', false),
];

/** Esc and F1–F12; a MacBook's Touch ID slot is shared out among the F-keys. */
export const FUNCTION_ROW: MacKey[] = [action('escape', 1.5, '', 'esc', false)].concat( // i18n: MacBook key-cap legend
  [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((n: number): MacKey => key(`f${n}`, KeyKind.Named, 13 / 12, '', `F${n}`, false)));

export const MAC_ROWS: MacKey[][] = [
  symbols('`~1!2@3#4$5%6^7&8*9(0)-_=+').concat([action('delete', 1.5, '', 'delete', true)]), // i18n: MacBook key-cap legend
  [action('tab', 1.5, '', 'tab', false)].concat(letters('qwertyuiop'), symbols('[{]}\\|')), // i18n: MacBook key-cap legend
  [action('caps', 1.75, '', 'caps lock', false)].concat(letters('asdfghjkl'), symbols(';:\'"'), // i18n: MacBook key-cap legend
    [action('return', 1.75, '', 'return', true)]), // i18n: MacBook key-cap legend
  [action('shift', 2.25, '⇧', 'shift', false)].concat(letters('zxcvbnm'), symbols(',<.>/?'), // i18n: MacBook key-cap legend
    [action('shift', 2.25, '⇧', 'shift', true)]), // i18n: MacBook key-cap legend
  // The arrows moved to the edit row: the modifiers either side of the
  // space bar are wider and Control has a right-hand key, as on a desktop
  // keyboard.
  [
    action('fn', 1, 'fn', '', false), // i18n: MacBook key-cap legend
    action('control', 1.25, '⌃', 'control', true), // i18n: MacBook key-cap legend
    action('option', 1.25, '⌥', 'option', true), // i18n: MacBook key-cap legend
    action('command', 1.5, '⌘', 'command', true), // i18n: MacBook key-cap legend
    action('space', 5.5, '', '', false),
    action('command', 1.5, '⌘', 'command', false), // i18n: MacBook key-cap legend
    action('option', 1.25, '⌥', 'option', false), // i18n: MacBook key-cap legend
    action('control', 1.25, '⌃', 'control', false), // i18n: MacBook key-cap legend
  ],
];

/** What the ASCII punctuation types in Chinese, as macOS Pinyin does. */
const CHINESE: Map<string, string> = new Map<string, string>([
  ['`', '·'], ['~', '～'], ['!', '！'], ['$', '￥'], ['^', '……'], ['(', '（'], [')', '）'], ['_', '——'],
  ['[', '【'], [']', '】'], ['{', '「'], ['}', '」'], ['\\', '、'], [';', '；'], [':', '：'],
  [',', '，'], ['.', '。'], ['<', '《'], ['>', '》'], ['?', '？'],
]);

/** Chinese punctuation for one keyboard; quotation marks alternate between opening and closing. */
export class ChinesePunctuation {
  private single: boolean = false;
  private double: boolean = false;

  map(char: string): string {
    if (char === '\'') {
      this.single = !this.single;
      return this.single ? '‘' : '’';
    }
    if (char === '"') {
      this.double = !this.double;
      return this.double ? '“' : '”';
    }
    return CHINESE.get(char) ?? char;
  }
}
