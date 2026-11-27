#!/usr/bin/env python3
"""Count the lines of non-test Rust source that name a provider or a session
domain (ADR 0341).

A line counts when it is code, not a comment, and holds a provider or domain
literal, a `Provider::` / `ChatApp::` variant, a per-app profile static, or a
session-id predicate. An item under `#[cfg(test)]` (found by counting braces,
which is good enough for rustfmt-formatted source) and every file under
`tests/` or named `tests.rs` is test code and is reported separately. The number is a trend, not a proof: it also counts the places
that legitimately name one provider (its own driver, the registry).

Usage: provider-census.py [--min N] [crates-dir]
"""
import collections
import pathlib
import re
import sys

CATEGORIES = {
    "app-literal": re.compile(r'"(codex|claude|catdesk|deepseek|chatgpt)"'),
    "provider-enum": re.compile(
        r"\bProvider::(Codex|Claude|Catdesk|Deepseek)\b|\bChatApp::\w+\b"
        r"|\b(CODEX|CLAUDE|CATDESK|DEEPSEEK)_APP\b"
        r"|\bapps::(CODEX|CLAUDE|CATDESK|DEEPSEEK)\b"
    ),
    "cli-domain": re.compile(
        r'"(orca|cli|codex-cli|claude-cli|agents:orca)"|"orca:|is_native_cli|native_cli\w*\('
    ),
    "cloud-domain": re.compile(r'"cloud"|"cloud:'),
    "mode-or-kind": re.compile(
        r'"(sidechat|plugin|native|native_app|chat|code|desktop)"'
    ),
    "id-predicate": re.compile(
        r"\b(cli::is_cli|cloud::is_cloud|cloud::parse|side_chat::is_child"
        r"|desktop_chat::app_of)\("
    ),
    "bundle-id": re.compile(r'"com\.(openai|anthropic|catpaw|deepseek)\.[\w.]+"'),
}


def main() -> None:
    args = sys.argv[1:]
    minimum = 1
    if args[:1] == ["--min"]:
        minimum = int(args[1])
        args = args[2:]
    root = pathlib.Path(
        args[0] if args else pathlib.Path(__file__).resolve().parent.parent / "crates"
    )
    files: dict[str, collections.Counter] = {}
    tests: collections.Counter = collections.Counter()
    for path in sorted(root.rglob("*.rs")):
        rel = path.relative_to(root).as_posix()
        if "/target/" in rel:
            continue
        test_file = "/tests/" in rel or rel.endswith("tests.rs")
        pending = False  # saw #[cfg(test)], waiting for its item
        depth = None  # brace depth inside a test item
        for line in path.read_text(errors="replace").splitlines():
            code = line.strip()
            in_test = test_file or pending or depth is not None
            if depth is not None:
                depth += code.count("{") - code.count("}")
                if depth <= 0:
                    depth = None
            elif code.startswith("#[cfg(test)]"):
                pending = True
                in_test = True
            elif pending and code and not code.startswith(("#[", "//")):
                pending = False
                opened = code.count("{") - code.count("}")
                if opened > 0:
                    depth = opened
                elif not code.endswith((";", "}", ",")):
                    pending = True  # a signature that continues on the next line
            if code.startswith("//"):
                continue
            hits = [name for name, rx in CATEGORIES.items() if rx.search(code)]
            if not hits:
                continue
            if in_test:
                tests[rel] += 1
                continue
            counter = files.setdefault(rel, collections.Counter())
            counter["lines"] += 1
            counter.update(hits)
    total: collections.Counter = collections.Counter()
    crates: collections.Counter = collections.Counter()
    for rel, counter in sorted(files.items(), key=lambda kv: (-kv[1]["lines"], kv[0])):
        total.update(counter)
        crates[rel.split("/")[0]] += counter["lines"]
        if counter["lines"] >= minimum:
            detail = " ".join(f"{k}={v}" for k, v in sorted(counter.items()) if k != "lines")
            print(f'{counter["lines"]:4d}  {rel}  {detail}')
    print(f'\nfiles {len(files)}  lines {total["lines"]}')
    print("by category: " + " ".join(f"{k}={v}" for k, v in sorted(total.items()) if k != "lines"))
    print("by crate: " + " ".join(f"{k}={v}" for k, v in crates.most_common()))
    print(f"test lines {sum(tests.values())} in {len(tests)} files")


if __name__ == "__main__":
    main()
