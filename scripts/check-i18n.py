#!/usr/bin/env python3
"""Checks the display-string convention of ADR 0412 (English and Simplified
Chinese). Run from anywhere in the repository:

    scripts/check-i18n.py           # exit 1 on a problem
    scripts/check-i18n.py --list    # also list every catalog key it read

Rust (src/muster/crates/muster-i18n/catalog/*.toml):
  - every entry has English and Simplified Chinese text (build.rs also
    rejects a missing locale and mismatched placeholders);
  - an entry whose Chinese text has no Chinese characters, or equals the
    English, is untranslated unless it says `same = true`;
  - every key is used somewhere in the workspace;
  - the crates that adopted the catalog (RUST_SCOPES) carry no new
    hardcoded user-visible literal: a string with Chinese characters, or an
    English sentence handed to a toast, an error or a ViewModel field;
  - the daemon crates (DAEMON_SCOPES), whose text crosses RPC as a catalog
    name (muster_agent::display_text), carry no hardcoded Chinese literal;
  - the crates whose errors carry catalog text (ERROR_SCOPES) build no
    error from an English literal or `format!` sentence: the message is
    `display!(daemon_errors::…)` or `display!(agent_errors::…)`. Other
    crates' English error text is still pending (PENDING).

Every catalog (all of the above and below):
  - Chinese text keeps the computer terms in GLOSSARY in English (agent,
    terminal, remote, token, prompt, diff, daemon, fork, trace, thread,
    context): where the English names one, the Chinese may not use the
    rendering GLOSSARY lists for it (智能体, 终端, 远程, …). Chinese text made
    only of glossary terms (and NAMES), such as "Terminal", counts as
    translated.

Apple (src/native/apple/MusterApp, Localizable.xcstrings):
  - every entry has an `en` and a `zh-Hans` string unit marked translated,
    with the same format specifiers, unless it says shouldTranslate: false;
  - every literal in a localizable SwiftUI initializer (Text("…"),
    Button("…"), …), every String(localized: "…") and every literal given
    to NSMenuItem(title:) or .toolTip = is a catalog key, and the AppKit
    ones come through String(localized:), since AppKit looks nothing up;
  - no other Swift string literal outside tests contains Chinese characters.

Android (values/ + values-zh-rCN/ strings.xml), HarmonyOS (base/ + zh_CN/
element/string.json) and Windows (Strings.resx + Strings.zh-Hans.resx):
  - both languages have the same keys, with the same format arguments; the
    Chinese text has Chinese characters and the English text has none
    (`core_locale`, the language tag the shell passes to the core, is exempt;
    Android strings marked translatable="false" and the HarmonyOS module
    descriptions live in the default language only);
  - every key is used, and every key the code names exists;
  - no shell source outside tests carries a Chinese literal, an English
    literal in a display call (Text("…"), a menu item, a tooltip, …) or an
    English sentence outside a log or exception call.

A line that must keep its literal says why in a trailing comment that starts
with `i18n:` (for example `// i18n: protocol` for a status word read from a
desktop app, `// i18n: verbatim` for text shown as written). Work that has
not adopted the convention yet is reported, not failed.
"""

from __future__ import annotations

import json
import re
import sys
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11, such as macOS's /usr/bin/python3
    tomllib = None

TABLE = re.compile(r"\[([A-Za-z0-9_-]+)\]")
PAIR = re.compile(r'([A-Za-z0-9_-]+)\s*=\s*("(?:[^"\\]|\\.)*"|true|false)\s*(?:#.*)?')


def load_toml(text: str) -> dict:
    """The catalog's TOML: tables of basic strings and booleans."""
    if tomllib is not None:
        return tomllib.loads(text)
    data: dict = {}
    table = data
    for number, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if m := TABLE.fullmatch(line):
            table = data.setdefault(m.group(1), {})
        elif m := PAIR.fullmatch(line):
            value = m.group(2)
            table[m.group(1)] = value == "true" if value in ("true", "false") else json.loads(value)
        else:
            raise ValueError(f"line {number}: unsupported TOML (needs Python 3.11): {line[:60]}")
    return data

ROOT = Path(__file__).resolve().parent.parent
CRATES = ROOT / "src/muster/crates"
CATALOG = CRATES / "muster-i18n/catalog"
APPLE = ROOT / "src/native/apple/MusterApp"
XCSTRINGS = APPLE / "Apps/Shared/Localizable.xcstrings"

# Rust sources whose display strings come from the catalog. A path here
# may not gain a hardcoded user-visible literal.
RUST_SCOPES = [
    CRATES / "muster-app-core/src",
    CRATES / "muster-ffi/src",
]
# Daemon sources: no hardcoded Chinese (English is the wire fallback).
DAEMON_SCOPES = [
    CRATES / "muster-agent/src",
    CRATES / "musterd/src",
]
# Sources whose errors (`Error::Invalid(…)` and the like) carry catalog text.
ERROR_SCOPES = [
    CRATES / "musterd/src",
    CRATES / "muster-agent/src",
]
# Swift sources whose literals the Apple checks read.
SWIFT_SCOPES = [
    APPLE / "Sources/MusterUI",
    APPLE / "Apps",
]
NATIVE = ROOT / "src/native"
# Work still on hardcoded strings: (name, what adopting means).
PENDING = [
    (
        "Rust daemon errors",
        "the crates below muster-agent (muster-platform, muster-terminal, muster-net): English error text sent over RPC carries keys (ADR 0412 slice 3b)",
    ),
]

HAN = re.compile(r"[㐀-鿿豈-﫿]")
# Computer terms Chinese text keeps in English (ADR 0412): the English
# pattern, and the renderings the Chinese may not use where the English has it.
GLOSSARY: dict[str, tuple[re.Pattern, tuple[str, ...]]] = {
    "subagent": (re.compile(r"\bsub-?agents?\b", re.I), ("子智能体", "子代理")),
    "agent": (re.compile(r"\bagents?\b", re.I), ("智能体", "代理")),
    "terminal": (re.compile(r"\bterminals?\b", re.I), ("终端",)),
    "remote": (re.compile(r"\bremote(ly)?\b", re.I), ("远程", "远端")),
    "token": (re.compile(r"\btokens?\b", re.I), ("令牌", "词元")),
    "prompt": (re.compile(r"\bprompts?\b", re.I), ("提示词", "提示")),
    "diff": (re.compile(r"\bdiffs?\b", re.I), ("差异",)),
    "daemon": (re.compile(r"\bdaemons?\b", re.I), ("守护进程", "守护程序")),
    "fork": (re.compile(r"\bfork(s|ed)?\b", re.I), ("分支", "派生", "分叉")),
    "trace": (re.compile(r"\btrac(e|es|ed|ing)\b", re.I), ("追踪", "跟踪")),
    "thread": (re.compile(r"\bthreads?\b", re.I), ("线程",)),
    "context": (re.compile(r"\bcontexts?\b", re.I), ("上下文",)),
}
# Names a Chinese text may keep beside a glossary term ("Git diff").
NAMES = {"git", "chrome"}

MARKER = re.compile(r"//\s*i18n:")
PLACEHOLDER_ANY = re.compile(r"\{[^{}]*\}")
PLACEHOLDER = re.compile(r"(?<!\{)\{([a-z_][a-z0-9_]*)\}(?!\})")

problems: list[str] = []


def problem(where: str, message: str) -> None:
    problems.append(f"{where}: {message}")


def rel(path: Path) -> str:
    return str(path.relative_to(ROOT))


def glossary_problem(en: str, zh: str) -> str | None:
    """The glossary term the Chinese renders instead of keeping it in English."""
    english = PLACEHOLDER_ANY.sub("", en)
    for term, (pattern, renderings) in GLOSSARY.items():
        if not pattern.search(english):
            continue
        for rendering in renderings:
            # 按提示 is "as prompted", not a prompt.
            text = zh.replace("按提示", "") if rendering == "提示" else zh
            if rendering in text:
                return f"zh-Hans renders {term!r} as {rendering!r}; keep it in English (ADR 0412 glossary)"
    return None


def glossary_only(zh: str) -> bool:
    """Chinese text made only of glossary terms and names ("Terminal")."""
    text = re.sub(r"%(\d+\$)?(ll|l|h)?[a-z@]|\{[^{}]*\}", "", zh)  # format arguments
    words = re.findall(r"[A-Za-z]+", text)
    return bool(words) and all(w.lower().rstrip("s") in GLOSSARY or w.lower() in NAMES for w in words)


# --- Rust -------------------------------------------------------------------


def rust_catalog() -> dict[str, dict]:
    entries: dict[str, dict] = {}
    for path in sorted(CATALOG.glob("*.toml")):
        domain = path.stem
        try:
            data = load_toml(path.read_text())
        except ValueError as e:  # tomllib.TOMLDecodeError is a ValueError
            problem(rel(path), f"invalid TOML: {e}")
            continue
        for key, entry in data.items():
            name = f"{domain}.{key}"
            if not isinstance(entry, dict):
                problem(rel(path), f"{key}: not a table")
                continue
            en, zh = entry.get("en", ""), entry.get("zh-Hans", "")
            same = entry.get("same") is True
            if not en.strip() or not zh.strip():
                problem(rel(path), f"{key}: missing en or zh-Hans")
            elif not same and not glossary_only(zh) and (zh == en or not HAN.search(zh)):
                problem(rel(path), f"{key}: zh-Hans is untranslated (mark `same = true` if intended)")
            if why := glossary_problem(en, zh):
                problem(rel(path), f"{key}: {why}")
            if HAN.search(en):
                problem(rel(path), f"{key}: en contains Chinese characters")
            if set(PLACEHOLDER.findall(en)) != set(PLACEHOLDER.findall(zh)):
                problem(rel(path), f"{key}: placeholders differ between en and zh-Hans")
            entries[name] = entry
    return entries


def rust_literals(text: str):
    """(line number, literal body) for every string literal outside comments."""
    i, n, line = 0, len(text), 1
    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
            i += 1
        elif text.startswith("//", i):
            end = text.find("\n", i)
            i = n if end < 0 else end
        elif text.startswith("/*", i):
            end = text.find("*/", i + 2)
            end = n if end < 0 else end + 2
            line += text.count("\n", i, end)
            i = end
        elif c == "r" and re.match(r'r#*"', text[i:i + 8]) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            hashes = len(re.match(r"r(#*)", text[i:]).group(1))
            start = i + 2 + hashes
            close = '"' + "#" * hashes
            end = text.find(close, start)
            end = n if end < 0 else end
            yield line, text[start:end]
            line += text.count("\n", i, end)
            i = end + len(close)
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            yield line, text[i + 1:j]
            line += text.count("\n", i, j)
            i = j + 1
        elif c == "'":
            # A char literal ('"', '\n', 'x') or a lifetime ('a).
            m = re.match(r"'(\\.|\\u\{[0-9a-fA-F]+\}|[^\\'])'", text[i:i + 12])
            i += len(m.group(0)) if m else 1
        else:
            i += 1


def strip_test_code(text: str) -> str:
    """The source with `#[cfg(test)]` (or `all(test, …)`) items blanked
    (line count kept)."""
    out = list(text)
    for m in re.finditer(r"#\[cfg\((?:test|all\(test\b[^\]]*\))\)\]", text):
        start = m.start()
        brace = text.find("{", m.end())
        semi = text.find(";", m.end())
        if brace < 0 or (0 <= semi < brace):
            continue
        depth, j = 0, brace
        while j < len(text):
            if text[j] == "{":
                depth += 1
            elif text[j] == "}":
                depth -= 1
                if depth == 0:
                    break
            j += 1
        for k in range(start, min(j + 1, len(text))):
            if out[k] != "\n":
                out[k] = " "
    return "".join(out)


# Calls whose string argument is never shown to a person.
NOT_DISPLAY = re.compile(
    r"(log::\w+!|\b(?:trace|debug|info|warn|error|eprintln|println|print|eprint|panic|unreachable|todo|unimplemented|assert\w*|debug_assert\w*)!"
    r"|\.expect\(|#\[error\(|\.context\(|\.with_context\(|\bformat_args!|\bwrite!|\bwriteln!|\binclude_str!|\benv!|\bconcat!)"
    r"[^;{}]*$"
)
ENGLISH_SENTENCE = re.compile(r"^[A-Z][a-z']+(?:[ ,][^\s]+){1,}")


def rust_hardcoded() -> None:
    for scope in RUST_SCOPES + DAEMON_SCOPES:
        chinese_only = scope in DAEMON_SCOPES
        for path in sorted(scope.rglob("*.rs")):
            if path.name in ("tests.rs",) or path.name.endswith("_tests.rs") or "tests" in path.relative_to(scope).parts[:-1]:
                continue
            raw = path.read_text()
            text = strip_test_code(raw)
            lines = raw.splitlines()
            for number, body in rust_literals(text):
                line = lines[number - 1] if number - 1 < len(lines) else ""
                if MARKER.search(line):
                    continue
                if HAN.search(body):
                    problem(f"{rel(path)}:{number}", f"hardcoded Chinese literal {body[:40]!r} (use t!, or mark `// i18n: <why>`)")
                    continue
                if chinese_only or not ENGLISH_SENTENCE.match(body):
                    continue
                # Text before the literal on its line and the line above.
                offset = line.find(body[:20]) if body else -1
                before = (lines[number - 2] if number >= 2 else "") + "\n" + (line[:offset] if offset >= 0 else line)
                if NOT_DISPLAY.search(before.replace("\n", " ")):
                    continue
                problem(f"{rel(path)}:{number}", f"hardcoded English literal {body[:40]!r} (use t!, or mark `// i18n: <why>`)")


ERROR_LITERAL = re.compile(
    r"\bError::(?:Invalid|NotFound|Unavailable|Conflict|UnknownOutcome|Busy|Timeout|Unauthorized)\(\s*"
    r"(?:String::from\(|format!\(\s*)?\"((?:[^\"\\\\]|\\\\.)*)\""
)


def rust_error_literals() -> None:
    """An error built from English in ERROR_SCOPES. A message that only
    joins placeholders (`"{name}: {error}"`) carries no words to translate."""
    for scope in ERROR_SCOPES:
        for path in sorted(scope.rglob("*.rs")):
            if path.name == "tests.rs" or path.name.endswith("_tests.rs") or "tests" in path.relative_to(scope).parts[:-1]:
                continue
            raw = path.read_text()
            text = strip_test_code(raw)
            lines = raw.splitlines()
            for m in ERROR_LITERAL.finditer(text):
                number = text.count("\n", 0, m.start()) + 1
                here = lines[number - 1] if number - 1 < len(lines) else ""
                above = lines[number - 2] if number >= 2 else ""
                if MARKER.search(here) or MARKER.search(above):
                    continue
                if not re.search(r"[A-Za-z]", PLACEHOLDER_ANY.sub("", m.group(1))):
                    continue
                problem(
                    f"{rel(path)}:{number}",
                    f"English error {m.group(1)[:40]!r} (use display!(daemon_errors::…) or display!(agent_errors::…), or mark `// i18n: <why>`)",
                )


def rust_unused(entries: dict[str, dict]) -> None:
    used: set[str] = set()
    pattern = re.compile(r"\b([a-z][a-z0-9_]*)::([A-Z][A-Z0-9_]*)\b")
    domains = {name.split(".")[0] for name in entries}
    for path in CRATES.rglob("*.rs"):
        if "target" in path.parts:
            continue
        for domain, key in pattern.findall(path.read_text()):
            if domain in domains:
                used.add(f"{domain}.{key.lower()}")
    for name in sorted(set(entries) - used):
        domain, key = name.split(".", 1)
        problem(f"{rel(CATALOG / (domain + '.toml'))}", f"{key}: unused key {domain}::{key.upper()}")


# --- Apple ------------------------------------------------------------------

SPECIFIER = re.compile(r"%(?:\d+\$)?[-+ #0]*\d*(?:\.\d+)?(?:lld|llu|ld|lu|lf|@|d|u|f|i|s|x|X|c)")
# AppKit text the status item sets (ADR 0437): AppKit never looks a literal
# up, so one must come through String(localized:).
APPKIT_TEXT = r"\bNSMenuItem\(\s*title:\s*|\.toolTip\s*=\s*"
APPKIT_LITERAL = re.compile(f"(?:{APPKIT_TEXT})$")
# Initializers and modifiers whose string-literal argument SwiftUI looks up
# in the catalog (a LocalizedStringKey). `String(localized:)` is the same
# for code that builds a String, and AppKit's text above must be one.
LOCALIZABLE_CALL = re.compile(
    r"(?:\b(?:Text|Button|Label|Toggle|Section|Picker|TextField|SecureField|Menu|LabeledContent|Link|"
    r"ContentUnavailableView|GroupBox|DisclosureGroup|Stepper|NavigationLink|ControlGroup|"
    r"navigationTitle|help|alert|confirmationDialog|accessibilityLabel|accessibilityHint|"
    r"accessibilityValue|badge|searchable)\(\s*|String\(\s*localized:\s*|"
    + APPKIT_TEXT
    + r")$"
)


def swift_literals(text: str):
    """(line, column, body) for every string literal outside comments,
    interpolations included as written (nested literals are not reported)."""
    i, n, line, column0 = 0, len(text), 1, 0

    def scan(i: int, close: str) -> int:
        """Index just past the literal's closing quote(s), from its body."""
        while i < n:
            if text.startswith(close, i):
                return i + len(close)
            if text[i] == "\\":
                if text.startswith("\\(", i):
                    depth, i = 1, i + 2
                    while i < n and depth:
                        if text[i] == '"':
                            i = scan(i + 1, '"')
                            continue
                        depth += {"(": 1, ")": -1}.get(text[i], 0)
                        i += 1
                    continue
                i += 2
                continue
            if close == '"' and text[i] == "\n":
                return i
            i += 1
        return n

    while i < n:
        c = text[i]
        if c == "\n":
            line, column0, i = line + 1, i + 1, i + 1
        elif text.startswith("//", i):
            end = text.find("\n", i)
            i = n if end < 0 else end
        elif text.startswith("/*", i):
            end = text.find("*/", i + 2)
            end = n if end < 0 else end + 2
            line += text.count("\n", i, end)
            last = text.rfind("\n", i, end)
            column0 = column0 if last < 0 else last + 1
            i = end
        elif c == '"':
            close = '\"\"\"' if text.startswith('\"\"\"', i) else '"'
            body_start = i + len(close)
            end = scan(body_start, close)
            yield line, i - column0, text[body_start:end - len(close)]
            line += text.count("\n", i, end)
            last = text.rfind("\n", i, end)
            column0 = column0 if last < 0 else last + 1
            i = end
        else:
            i += 1


INTERPOLATION_START = "\\("


def swift_key(literal: str) -> str:
    """A Swift literal as the catalog spells its key: unescaped, with each
    interpolation a wildcard (the compiler picks the specifier by type)."""
    out, i, n = [], 0, len(literal)
    while i < n:
        if literal.startswith(INTERPOLATION_START, i):
            depth, i = 1, i + 2
            quoted = False
            while i < n and depth:
                ch = literal[i]
                if ch == "\\":
                    i += 2
                    continue
                if ch == '"':
                    quoted = not quoted
                elif not quoted:
                    depth += {"(": 1, ")": -1}.get(ch, 0)
                i += 1
            out.append("\x00")
            continue
        if literal[i] == "\\" and i + 1 < n:
            out.append({"n": "\n", "t": "\t", '"': '"', "\\": "\\", "'": "'"}.get(literal[i + 1], literal[i + 1]))
            i += 2
            continue
        out.append(literal[i])
        i += 1
    return "".join(out)


def catalog_pattern(key: str) -> str:
    return SPECIFIER.sub("\x00", key).replace("%%", "%")


def apple_catalog(path: Path = XCSTRINGS, info_plist: bool = False) -> dict[str, dict] | None:
    """The catalog's entries, after checking each has both languages.

    In an InfoPlist catalog the keys are Info.plist keys, not text: an entry
    without an English value compiles to `"<key>" = "<key>"` in
    en.lproj/InfoPlist.strings, which overrides Info.plist (the app menu then
    read "About CFBundleDisplayName"). So every entry there needs `en`, even
    one marked shouldTranslate: false."""
    if not path.exists():
        return None
    data = json.loads(path.read_text())
    if data.get("sourceLanguage") != "en":
        problem(rel(path), "sourceLanguage must be en")
    strings = data.get("strings", {})
    for key, entry in strings.items():
        if entry.get("shouldTranslate") is False:
            unit = entry.get("localizations", {}).get("en", {}).get("stringUnit")
            if info_plist and not (unit and unit.get("value", "").strip()):
                problem(rel(path), f"{key!r}: missing en (Xcode would show the key itself)")
            continue
        units = {}
        for language in ("en", "zh-Hans"):
            unit = entry.get("localizations", {}).get(language, {}).get("stringUnit")
            if not unit or not unit.get("value", "").strip():
                problem(rel(path), f"{key!r}: missing {language}")
                continue
            if unit.get("state") != "translated":
                problem(rel(path), f"{key!r}: {language} is {unit.get('state')!r}, not translated")
            units[language] = unit["value"]
        if len(units) == 2:
            en, zh = units["en"], units["zh-Hans"]
            if HAN.search(en):
                problem(rel(path), f"{key!r}: en contains Chinese characters")
            if not HAN.search(zh) and re.search(r"[A-Za-z]{2}", zh) and not glossary_only(zh):
                problem(rel(path), f"{key!r}: zh-Hans is untranslated (set shouldTranslate: false if intended)")
            if why := glossary_problem(en, zh):
                problem(rel(path), f"{key!r}: {why}")
            plain = lambda v: sorted(re.sub(r"%\d+\$", "%", m) for m in SPECIFIER.findall(v))
            if plain(en) != plain(zh):
                problem(rel(path), f"{key!r}: format specifiers differ between en and zh-Hans")
    return strings


def swift_sources():
    for scope in SWIFT_SCOPES:
        for path in sorted(scope.rglob("*.swift")):
            if "Tests" in path.parts or path.name.endswith(".generated.swift"):
                continue
            yield path


def apple_checks(strings: dict[str, dict]) -> None:
    keys = {catalog_pattern(key) for key in strings}
    for path in swift_sources():
        text = path.read_text()
        lines = text.splitlines()
        for number, column, literal in swift_literals(text):
            line = lines[number - 1] if number - 1 < len(lines) else ""
            if MARKER.search(line):
                continue
            key = swift_key(literal)
            if LOCALIZABLE_CALL.search(line[:column]):
                if key.strip("\x00 ") and key not in keys:
                    problem(f"{rel(path)}:{number}", f"{literal[:50]!r} is not in Localizable.xcstrings")
                if key.strip("\x00 ") and APPKIT_LITERAL.search(line[:column]):
                    problem(f"{rel(path)}:{number}", f"{literal[:40]!r} is shown untranslated by AppKit (wrap it in String(localized:))")
            elif HAN.search(key) and key not in keys:
                problem(f"{rel(path)}:{number}", f"hardcoded Chinese literal {literal[:40]!r} (use String(localized:), or mark `// i18n: <why>`)")


# --- Android, HarmonyOS, Windows ---------------------------------------------

# The language tag each shell passes to the core; the same text in both.
CORE_LOCALE = "core_locale"
# printf-style arguments (Android, HarmonyOS) and .NET composite-format items.
PRINTF = re.compile(r"%(?:(\d+)\$)?[-+ #0]*\d*(?:\.\d+)?[sdfxXc]")
COMPOSITE = re.compile(r"(?<!\{)\{(\d+)(?:[,:][^}]*)?\}")


@dataclass
class Shell:
    name: str
    english: Path
    chinese: Path
    load: Callable[[Path], dict[str, str]]
    arguments: Callable[[str], list[str]]
    sources: list[Path]
    suffixes: tuple[str, ...]
    language: str  # literal syntax: kotlin, ts or cs
    # Where the code names a key: pattern with one group, the key.
    key_use: re.Pattern
    # Files besides the sources that may name a key (manifests, module.json5).
    key_files: list[Path]
    # Calls whose string-literal argument is shown to a person.
    display_call: re.Pattern
    # Calls whose string-literal argument is never shown (logs, exceptions).
    not_display: re.Pattern
    # Keys that live in the default language only.
    english_only: Callable[[str], bool] = lambda key: False
    exclude: tuple[str, ...] = ()
    english_only_keys: set[str] = field(default_factory=set)


def android_strings(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    for item in ET.parse(path).getroot().findall("string"):
        name = item.get("name", "")
        text = "".join(item.itertext())
        out[name] = text
        if item.get("translatable") == "false":
            ANDROID_UNTRANSLATABLE.add(name)
    return out


ANDROID_UNTRANSLATABLE: set[str] = set()


def harmony_strings(path: Path) -> dict[str, str]:
    return {item["name"]: item["value"] for item in json.loads(path.read_text()).get("string", [])}


def resx_strings(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    for item in ET.parse(path).getroot().findall("data"):
        if item.get("type") or item.get("mimetype"):
            continue
        value = item.find("value")
        out[item.get("name", "")] = "" if value is None or value.text is None else value.text
    return out


def printf_arguments(text: str) -> list[str]:
    found = PRINTF.findall(text)
    return sorted(m or str(i + 1) for i, m in enumerate(found))


def composite_arguments(text: str) -> list[str]:
    return sorted(set(COMPOSITE.findall(text)))


ANDROID = NATIVE / "android/muster"
HARMONY = NATIVE / "harmonyos/muster"
WINDOWS = NATIVE / "windows"

SHELLS = [
    Shell(
        name="Android",
        english=ANDROID / "app/src/main/res/values/strings.xml",
        chinese=ANDROID / "app/src/main/res/values-zh-rCN/strings.xml",
        load=android_strings,
        arguments=printf_arguments,
        sources=[ANDROID / "app/src/main/kotlin", ANDROID / "core/src/main/kotlin"],
        suffixes=(".kt",),
        language="kotlin",
        key_use=re.compile(r"\bR\.string\.([A-Za-z0-9_]+)|@string/([A-Za-z0-9_]+)"),
        key_files=[ANDROID / "app/src/main/AndroidManifest.xml", ANDROID / "app/src/main/res"],
        display_call=re.compile(
            r"(?:\b(?:Text|Tab|Button|TextButton|OutlinedButton|DropdownMenuItem|Toast\.makeText\([^,]*,)\(\s*"
            r"|\b(?:text|label|title|placeholder|contentDescription|supportingText|message|confirmText|dismissText)\s*=\s*"
            r"|\.(?:setTitle|setMessage|setContentTitle|setContentText|setPositiveButton|setNegativeButton)\(\s*)$"
        ),
        not_display=re.compile(
            r"(?:\bLog\.[vdiwe]\(|\bprintln\(|\brequire\w*\(|\bcheck\w*\(|\berror\(|\bthrow\b|\bassert\w*\(|\bTODO\(|Exception\()"
        ),
        english_only=lambda key: key in ANDROID_UNTRANSLATABLE,
    ),
    Shell(
        name="HarmonyOS",
        english=HARMONY / "entry/src/main/resources/base/element/string.json",
        chinese=HARMONY / "entry/src/main/resources/zh_CN/element/string.json",
        load=harmony_strings,
        arguments=printf_arguments,
        sources=[HARMONY / "entry/src/main/ets"],
        suffixes=(".ets", ".ts"),
        language="ts",
        key_use=re.compile(r"\bapp\.string\.([A-Za-z0-9_]+)|\$string:([A-Za-z0-9_]+)|getStringByNameSync\(\s*['\"]([A-Za-z0-9_]+)"),
        key_files=[HARMONY / "entry/src/main/module.json5", HARMONY / "AppScope/app.json5"],
        display_call=re.compile(
            r"(?:\b(?:Text|Span|Button|Toggle|Tab|TabContent|MenuItem|Search)\(\s*"
            r"|\.(?:accessibilityText|accessibilityDescription|tabBar|title|placeholder)\(\s*"
            r"|\b(?:placeholder|message|title|content|value|text|label|subtitle|primaryTitle|secondaryTitle|confirm|cancel)\s*:\s*)$"
        ),
        not_display=re.compile(r"(?:\bhilog\.\w+\(|\bconsole\.\w+\(|\bLogger\.\w+\(|\bthrow\b|\bnew Error\(|\bError\()"),
        english_only=lambda key: key in ("module_desc", "entry_desc"),
        exclude=("proto",),
    ),
    Shell(
        name="Windows",
        english=WINDOWS / "Strings.resx",
        chinese=WINDOWS / "Strings.zh-Hans.resx",
        load=resx_strings,
        arguments=composite_arguments,
        sources=[WINDOWS],
        suffixes=(".cs",),
        language="cs",
        key_use=re.compile(r"\bL\.[TF]\(\s*\"([A-Za-z0-9_]+)\""),
        key_files=[],
        display_call=re.compile(
            r"(?:\bnew\s+(?:ToolStripMenuItem|ToolStripButton|ToolStripLabel|ColumnHeader|TabPage)\(\s*"
            r"|\bMessageBox\.Show\([^\"]*"
            r"|\.(?:SetToolTip|Add)\([^\"]*?"
            r"|\b(?:Text|Caption|ToolTipText|AccessibleName|AccessibleDescription|PlaceholderText|Title|Description)\s*=\s*)$"
        ),
        not_display=re.compile(
            r"(?:\bDebug\.\w+\(|\bTrace\.\w+\(|\bConsole\.\w+\(|\bthrow\b|Exception\(|\bLog\w*\(|\bnameof\()"
        ),
        exclude=("bin", "obj", "installer"),
    ),
]


def c_literals(text: str, language: str):
    """(line, column, body) for each string literal outside comments, in
    Kotlin, TypeScript/ArkTS or C#. Interpolated expressions become \\x00;
    literals nested in them are not reported. Char literals are skipped."""
    n = len(text)
    starts = {
        "kotlin": ['"""', '"'],
        "ts": ["'", '"', "`"],
        "cs": ['$@"', '@$"', '$"""', '"""', '$"', '@"', '"'],
    }[language]
    results: list[tuple[int, int, str]] = []

    def skip_expression(i: int, close: str) -> int:
        """Past an interpolated expression starting at i, up to `close`."""
        depth = 1
        while i < n and depth:
            ch = text[i]
            if ch in "\"'`" and not (language != "ts" and ch == "'" ):
                i = read(i, report=False)
                continue
            if ch == "{" or (close == ")" and ch == "("):
                depth += 1
            elif ch == close or (close == "}" and ch == "}"):
                depth -= 1
            i += 1
        return i

    def read(i: int, report: bool = True) -> int:
        """Reads the literal starting at i; returns the index past it."""
        opener = next((s for s in starts if text.startswith(s, i)), None)
        if opener is None:
            return i + 1
        raw = '"""' in opener
        verbatim = "@" in opener
        interpolated = (
            (language == "cs" and "$" in opener)
            or (language == "kotlin")
            or (language == "ts" and opener == "`")
        )
        close = '"""' if raw else opener[-1]
        j, body = i + len(opener), []
        while j < n:
            if text.startswith(close, j):
                if verbatim and text.startswith('""', j):
                    body.append('"')
                    j += 2
                    continue
                j += len(close)
                break
            ch = text[j]
            if ch == "\n" and not (raw or verbatim or opener == "`"):
                break
            if ch == "\\" and not (raw or verbatim):
                body.append(text[j:j + 2])
                j += 2
                continue
            if interpolated and language == "kotlin" and ch == "$":
                if text.startswith("${", j):
                    j = skip_expression(j + 2, "}")
                    body.append("\x00")
                    continue
                m = re.match(r"\$[A-Za-z_][A-Za-z0-9_.]*", text[j:])
                if m:
                    j += len(m.group(0))
                    body.append("\x00")
                    continue
            if interpolated and language == "ts" and text.startswith("${", j):
                j = skip_expression(j + 2, "}")
                body.append("\x00")
                continue
            if interpolated and language == "cs" and ch == "{":
                if text.startswith("{{", j):
                    body.append("{")
                    j += 2
                    continue
                j = skip_expression(j + 1, "}")
                body.append("\x00")
                continue
            body.append(ch)
            j += 1
        if report:
            line = text.count("\n", 0, i) + 1
            column = i - (text.rfind("\n", 0, i) + 1)
            results.append((line, column, "".join(body)))
        return j

    i = 0
    while i < n:
        c = text[i]
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = n if end < 0 else end
        elif text.startswith("/*", i):
            end = text.find("*/", i + 2)
            i = n if end < 0 else end + 2
        elif c == "'" and language in ("kotlin", "cs"):
            m = re.match(r"'(\\u[0-9a-fA-F]{4}|\\.|[^\\'])'", text[i:i + 8])
            i += len(m.group(0)) if m else 1
        elif any(text.startswith(s, i) for s in starts) and (
            c not in "$@" or i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")
        ):
            i = read(i)
        else:
            i += 1
    return results


def shell_catalog(shell: Shell) -> tuple[dict[str, str], dict[str, str]] | None:
    if not shell.english.exists():
        problem(rel(shell.english.parent), "missing; see ADR 0412")
        return None
    english = shell.load(shell.english)
    chinese = shell.load(shell.chinese) if shell.chinese.exists() else {}
    if not shell.chinese.exists():
        problem(rel(shell.chinese.parent), "missing; see ADR 0412")
    where_en, where_zh = rel(shell.english), rel(shell.chinese)
    for key, en in english.items():
        if HAN.search(en):
            problem(where_en, f"{key}: English text contains Chinese characters")
        if shell.english_only(key):
            if key in chinese:
                problem(where_zh, f"{key}: lives in the default language only")
            continue
        if key not in chinese:
            problem(where_zh, f"{key}: missing")
            continue
        zh = chinese[key]
        if key != CORE_LOCALE and not HAN.search(zh) and not glossary_only(zh):
            problem(where_zh, f"{key}: untranslated {zh[:40]!r}")
        if why := glossary_problem(en, zh):
            problem(where_zh, f"{key}: {why}")
        if shell.arguments(en) != shell.arguments(zh):
            problem(where_zh, f"{key}: format arguments differ from the English")
    for key in sorted(set(chinese) - set(english)):
        problem(where_zh, f"{key}: not in the default language")
    if english.get(CORE_LOCALE) != "en" or chinese.get(CORE_LOCALE) != "zh-Hans":
        problem(where_en, f"{CORE_LOCALE} must be `en` in English and `zh-Hans` in Chinese")
    return english, chinese


def shell_sources(shell: Shell):
    for scope in shell.sources:
        for path in sorted(scope.rglob("*")):
            if path.suffix in shell.suffixes and not set(path.relative_to(scope).parts[:-1]) & set(shell.exclude):
                yield path


def shell_checks(shell: Shell, english: dict[str, str]) -> None:
    used: set[str] = set()
    key_files = [p for f in shell.key_files for p in ([f] if f.is_file() else sorted(f.rglob("*.xml")) if f.exists() else [])]
    for path in key_files:
        for groups in shell.key_use.findall(path.read_text()):
            used.update(g for g in (groups if isinstance(groups, tuple) else (groups,)) if g)
    for path in shell_sources(shell):
        text = path.read_text()
        lines = text.splitlines()
        for number, line in enumerate(lines, 1):
            for groups in shell.key_use.findall(line):
                for key in (groups if isinstance(groups, tuple) else (groups,)):
                    if not key:
                        continue
                    used.add(key)
                    if key not in english:
                        problem(f"{rel(path)}:{number}", f"{key} is not in {shell.english.name}")
        for number, column, body in c_literals(text, shell.language):
            line = lines[number - 1] if number - 1 < len(lines) else ""
            if MARKER.search(line):
                continue
            plain = body.replace("\x00", "")
            if HAN.search(plain):
                problem(f"{rel(path)}:{number}", f"hardcoded Chinese literal {plain[:40]!r} (use the string catalog, or mark `// i18n: <why>`)")
                continue
            before = line[:column]
            if shell.display_call.search(before) and re.search(r"[A-Za-z]{2}", plain) and not shell.key_use.search(before + '"' + body + '"'):
                if not shell.not_display.search(before):
                    problem(f"{rel(path)}:{number}", f"display literal {plain[:40]!r} (use the string catalog, or mark `// i18n: <why>`)")
                continue
            if ENGLISH_SENTENCE.match(plain):
                context = (lines[number - 2] if number >= 2 else "") + " " + before
                if not shell.not_display.search(context):
                    problem(f"{rel(path)}:{number}", f"English sentence {plain[:40]!r} (use the string catalog, or mark `// i18n: <why>`)")
    for key in sorted(set(english) - used - {CORE_LOCALE} - shell.english_only_keys):
        if shell.english_only(key) and shell.name == "HarmonyOS":
            continue
        problem(rel(shell.english), f"{key}: unused")


# --- main -------------------------------------------------------------------


def main() -> int:
    entries = rust_catalog()
    rust_unused(entries)
    rust_hardcoded()
    rust_error_literals()
    strings = apple_catalog()
    if strings is None:
        problem(rel(XCSTRINGS.parent), "Localizable.xcstrings is missing")
    else:
        apple_checks(strings)
    for info in sorted((APPLE / "Apps").glob("*/InfoPlist.xcstrings")):
        apple_catalog(info, info_plist=True)
    counts = []
    for shell in SHELLS:
        catalogs = shell_catalog(shell)
        if catalogs is not None:
            shell_checks(shell, catalogs[0])
            counts.append(f"{len(catalogs[0])} {shell.name}")
    if "--list" in sys.argv[1:]:
        for name in sorted(entries):
            print(f"rust {name}")
        for key in sorted(strings or {}):
            print(f"apple {key!r}")
    for name, adopting in PENDING:
        print(f"i18n: pending (not checked): {name}: {adopting}")
    for line in problems:
        print(f"i18n: {line}", file=sys.stderr)
    if problems:
        print(f"i18n: {len(problems)} problem(s); see ADR 0412", file=sys.stderr)
        return 1
    print(f"i18n: {len(entries)} Rust, {len(strings or {})} Apple, {', '.join(counts)} entries follow ADR 0412")
    return 0


if __name__ == "__main__":
    sys.exit(main())
