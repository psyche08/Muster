#!/usr/bin/env python3
"""Check that every text the app shows has a translation in each language.

SwiftUI looks a string literal up as a localization key in Text("…"),
Button("…"), Label("…", …) and the like, with each interpolation turned
into a format specifier (%@ for text, %lld for integers). This script finds
those literals in Sources/ReviewAgentApp and checks Bundle/<lang>.lproj/
Localizable.strings: every key is translated, no translation is unused, and
each translation keeps the key's specifiers.

    python3 scripts/check-strings.py
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ROOT / "Sources" / "ReviewAgentApp"
LANGUAGES = ["zh-Hans"]

# Calls whose first string argument is a localization key, and (key, value) tuples.
KEYED = re.compile(
    r'(?:\b(?:Text|Button|Label|Toggle|Section|TextField|SecureField|Picker|LabeledContent|ContentUnavailableView|'
    r'DisclosureGroup|ProgressView|TableColumn|Window|CommandMenu|Link|Badge|navigationTitle|help)\(|'
    r'String\(localized:\s*|prompt:\s*|return\s+|[\[,]\s*\()"((?:[^"\\]|\\.)*)"')
# Interpolations and the specifier SwiftUI makes of them, by expression.
INTEGERS = {"review.open", "overview.queued", "round.dropped.count", "round.number", "memory.hits",
            "repo.notProposed", "overview?.running ?? 0", "overview?.queued ?? 0"}
INTERPOLATION = re.compile(r"\\\(((?:[^()]|\([^()]*\))*)\)")
# Literals in a `return` that are not shown text.
NOT_TEXT = {"", "—", "English", "Simplified Chinese", "Japanese", "main", "memory", "bottom"}


def keys_in_sources() -> dict[str, str]:
    found: dict[str, str] = {}
    for path in sorted(SOURCES.glob("*.swift")):
        for number, line in enumerate(path.read_text().splitlines(), 1):
            if line.strip().startswith("//"):
                continue
            for match in KEYED.finditer(line):
                literal = match.group(1)
                if literal in NOT_TEXT:
                    continue
                key = INTERPOLATION.sub(lambda m: "%lld" if m.group(1) in INTEGERS else "%@", literal)
                found.setdefault(key, f"{path.name}:{number}")
    return found


def strings_file(path: Path) -> dict[str, str]:
    pairs = re.findall(r'^"((?:[^"\\]|\\.)*)"\s*=\s*"((?:[^"\\]|\\.)*)";\s*$', path.read_text(), re.M)
    return {k.replace('\\"', '"'): v.replace('\\"', '"') for k, v in pairs}


def specifiers(text: str) -> list[str]:
    """The kinds of format specifiers, ignoring order: a translation may use %1$@ and %2$@."""
    return sorted(re.findall(r"%(?:\d+\$)?(lld|@)", text.replace("%%", "")))


def main() -> int:
    keys = keys_in_sources()
    problems: list[str] = []
    for language in LANGUAGES:
        table = strings_file(ROOT / "Bundle" / f"{language}.lproj" / "Localizable.strings")
        for key, where in sorted(keys.items(), key=lambda kv: kv[1]):
            if key not in table:
                problems.append(f"{language}: no translation for {key!r} ({where})")
            elif specifiers(key) != specifiers(table[key]):
                problems.append(f"{language}: {key!r} and its translation differ in format specifiers")
        for key in sorted(set(table) - set(keys)):
            problems.append(f"{language}: unused translation {key!r}")
    for problem in problems:
        print(problem)
    print(f"{len(keys)} keys, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
