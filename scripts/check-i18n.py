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
    English sentence handed to a toast, an error or a ViewModel field.

Apple (src/native/apple/MusterApp, Localizable.xcstrings):
  - every entry has an `en` and a `zh-Hans` string unit marked translated,
    with the same format specifiers, unless it says shouldTranslate: false;
  - every literal in a localizable SwiftUI initializer (Text("…"),
    Button("…"), …) and every String(localized: "…") is a catalog key;
  - no other Swift string literal outside tests contains Chinese characters.

A line that must keep its literal says why in a trailing comment that starts
with `i18n:` (for example `// i18n: protocol` for a status word read from a
desktop app, `// i18n: verbatim` for text shown as written). Platforms that
have not adopted the convention yet are reported, not failed.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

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
# Swift sources whose literals the Apple checks read.
SWIFT_SCOPES = [
    APPLE / "Sources/MusterUI",
    APPLE / "Apps",
]
# Platforms still on hardcoded strings: (name, what adopting means).
PENDING = [
    ("Android", "values/ + values-zh-rCN/ string resources"),
    ("HarmonyOS", "base/ + zh_CN/ + en_US/ element/string.json"),
    ("Windows", "Strings/en-US + Strings/zh-CN .resw resources"),
    ("Rust daemon text", "muster-agent / musterd strings sent over RPC carry keys"),
]

HAN = re.compile(r"[㐀-鿿豈-﫿]")
MARKER = re.compile(r"//\s*i18n:")
PLACEHOLDER = re.compile(r"(?<!\{)\{([a-z_][a-z0-9_]*)\}(?!\})")

problems: list[str] = []


def problem(where: str, message: str) -> None:
    problems.append(f"{where}: {message}")


def rel(path: Path) -> str:
    return str(path.relative_to(ROOT))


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
            elif not same and (zh == en or not HAN.search(zh)):
                problem(rel(path), f"{key}: zh-Hans is untranslated (mark `same = true` if intended)")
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
    """The source with `#[cfg(test)]` items blanked (line count kept)."""
    out = list(text)
    for m in re.finditer(r"#\[cfg\(test\)\]", text):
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
    for scope in RUST_SCOPES:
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
                if not ENGLISH_SENTENCE.match(body):
                    continue
                # Text before the literal on its line and the line above.
                offset = line.find(body[:20]) if body else -1
                before = (lines[number - 2] if number >= 2 else "") + "\n" + (line[:offset] if offset >= 0 else line)
                if NOT_DISPLAY.search(before.replace("\n", " ")):
                    continue
                problem(f"{rel(path)}:{number}", f"hardcoded English literal {body[:40]!r} (use t!, or mark `// i18n: <why>`)")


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
# Initializers and modifiers whose string-literal argument SwiftUI looks up
# in the catalog (a LocalizedStringKey). `String(localized:)` is the same
# for code that builds a String.
LOCALIZABLE_CALL = re.compile(
    r"(?:\b(?:Text|Button|Label|Toggle|Section|Picker|TextField|SecureField|Menu|LabeledContent|Link|"
    r"ContentUnavailableView|GroupBox|DisclosureGroup|Stepper|NavigationLink|ControlGroup|"
    r"navigationTitle|help|alert|confirmationDialog|accessibilityLabel|accessibilityHint|"
    r"accessibilityValue|badge|searchable)\(\s*|String\(\s*localized:\s*)$"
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


def apple_catalog(path: Path = XCSTRINGS) -> dict[str, dict] | None:
    """The catalog's entries, after checking each has both languages."""
    if not path.exists():
        return None
    data = json.loads(path.read_text())
    if data.get("sourceLanguage") != "en":
        problem(rel(path), "sourceLanguage must be en")
    strings = data.get("strings", {})
    for key, entry in strings.items():
        if entry.get("shouldTranslate") is False:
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
            if not HAN.search(zh) and re.search(r"[A-Za-z]{2}", zh):
                problem(rel(path), f"{key!r}: zh-Hans is untranslated (set shouldTranslate: false if intended)")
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
            elif HAN.search(key) and key not in keys:
                problem(f"{rel(path)}:{number}", f"hardcoded Chinese literal {literal[:40]!r} (use String(localized:), or mark `// i18n: <why>`)")


# --- main -------------------------------------------------------------------


def main() -> int:
    entries = rust_catalog()
    rust_unused(entries)
    rust_hardcoded()
    strings = apple_catalog()
    if strings is None:
        problem(rel(XCSTRINGS.parent), "Localizable.xcstrings is missing")
    else:
        apple_checks(strings)
    for info in sorted((APPLE / "Apps").glob("*/InfoPlist.xcstrings")):
        apple_catalog(info)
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
    print(f"i18n: {len(entries)} Rust entries and {len(strings or {})} Apple entries follow ADR 0412")
    return 0


if __name__ == "__main__":
    sys.exit(main())
