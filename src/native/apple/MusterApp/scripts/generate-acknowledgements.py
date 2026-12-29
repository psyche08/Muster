#!/usr/bin/env python3
"""Generate the Apple app's open-source acknowledgements (ADR 0018).

Lists every third-party package that ships in Muster.app or the iOS app:
the Rust crates reachable through normal (not build or dev) dependencies from
the crates the Apple builds link or bundle, for the macOS and iOS targets
(the Muster workspace and the bundled port-forwarding helper's own one), and
the Swift packages pinned in Package.resolved. Writes
Sources/MusterUI/Acknowledgements.generated.swift.

Run from anywhere after a dependency change:

    python3 src/native/apple/MusterApp/scripts/generate-acknowledgements.py

It calls `cargo metadata --locked`, which may download crate manifests.
"""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys

APP = pathlib.Path(__file__).resolve().parent.parent
REPO = APP.parents[3]
OUTPUT = APP / "Sources" / "MusterUI" / "Acknowledgements.generated.swift"

# Each Cargo workspace with the crates whose artifacts the Apple builds link
# (muster-ffi, muster-fileguard-ffi for the macOS file-protection extension)
# or bundle (scripts/install-mac.sh: musterd, the muster CLI, the browser
# host, the panel helper and the l4forwarder port-forwarding helper).
WORKSPACES = (
    (
        REPO / "src" / "muster",
        ("muster-ffi", "muster-fileguard-ffi", "musterd", "muster-cli", "muster-browser", "muster-platform"),
    ),
    (REPO / "addons" / "l4forwarder", ("l4forwarder",)),
)
PLATFORMS = ("aarch64-apple-darwin", "x86_64-apple-darwin", "aarch64-apple-ios")


def cargo_packages() -> dict[str, dict]:
    found: dict[str, dict] = {}
    for workspace, roots in WORKSPACES:
        for platform in PLATFORMS:
            found.update(workspace_packages(workspace, roots, platform))
    return found


def workspace_packages(workspace: pathlib.Path, root_names: tuple[str, ...], platform: str) -> dict[str, dict]:
    found: dict[str, dict] = {}
    meta = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", platform],
            cwd=workspace,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    )
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    roots = [pid for pid, p in packages.items() if p["source"] is None and p["name"] in root_names]
    missing = set(root_names) - {packages[pid]["name"] for pid in roots}
    if missing:
        raise SystemExit(f"{workspace}: no workspace crate named {', '.join(sorted(missing))}")
    seen: set[str] = set()
    stack = list(roots)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    for pid in seen:
        package = packages[pid]
        if package["source"] is None:
            continue
        key = f'{package["name"]} {package["version"]}'
        found[key] = {
            "name": package["name"],
            "version": package["version"],
            "license": package.get("license") or ("See license file" if package.get("license_file") else "Unspecified"),
            "url": package.get("repository") or package.get("homepage") or f'https://crates.io/crates/{package["name"]}',
        }
    return found


SWIFT_LICENSES = {
    "swift-protobuf": "Apache-2.0",
    "swift-markdown-ui": "MIT",
    "networkimage": "MIT",
    "swift-cmark": "BSD-2-Clause",
}


def swift_packages() -> list[dict]:
    resolved = json.loads((APP / "Package.resolved").read_text())
    result = []
    for pin in resolved["pins"]:
        identity = pin["identity"]
        location = pin["location"].removesuffix(".git")
        result.append(
            {
                "name": location.rsplit("/", 1)[-1],
                "version": pin["state"].get("version") or pin["state"].get("revision", "")[:12],
                "license": SWIFT_LICENSES.get(identity, "See repository"),
                "url": location,
            }
        )
    return result


# JavaScript shipped as app resources (ADR 0010): mermaid's minified bundle
# and the libraries it bundles. Update with the pinned file.
BUNDLED_SCRIPTS = [
    {"name": "mermaid", "version": "12.4.1", "license": "MIT", "url": "https://github.com/mermaid-js/mermaid"},
    {"name": "cytoscape (in mermaid)", "version": "bundled", "license": "MIT", "url": "https://github.com/cytoscape/cytoscape.js"},
    {"name": "d3 (in mermaid)", "version": "bundled", "license": "ISC", "url": "https://github.com/d3/d3"},
    {"name": "DOMPurify (in mermaid)", "version": "bundled", "license": "MPL-2.0 OR Apache-2.0", "url": "https://github.com/cure53/DOMPurify"},
    {"name": "elkjs (in mermaid)", "version": "bundled", "license": "EPL-2.0", "url": "https://github.com/kieler/elkjs"},
    {"name": "KaTeX (in mermaid)", "version": "bundled", "license": "MIT", "url": "https://github.com/KaTeX/KaTeX"},
    {"name": "lodash (in mermaid)", "version": "bundled", "license": "MIT", "url": "https://github.com/lodash/lodash"},
]


def swift_literal(text: str) -> str:
    return json.dumps(text, ensure_ascii=False)


def entries(items: list[dict]) -> str:
    return "\n".join(
        f'        .init(name: {swift_literal(i["name"])}, version: {swift_literal(i["version"])}, '
        f'license: {swift_literal(i["license"])}, url: {swift_literal(i["url"])}),'
        for i in items
    )


def main() -> int:
    packages = list(cargo_packages().values())
    # The protocol adapters are vendored in a workspace crate.
    packages.append({"name": "CC Switch", "version": "c4c6674", "license": "MIT",
                     "url": "https://github.com/farion1231/cc-switch/tree/c4c6674d53fcbe511d9880bd089f2ee062ab169a"})
    rust = sorted(packages, key=lambda p: (p["name"].lower(), p["version"]))
    swift = sorted(swift_packages(), key=lambda p: p["name"].lower())
    OUTPUT.write_text(
        "// Generated by scripts/generate-acknowledgements.py. Do not edit.\n"
        "// Third-party open-source packages shipped in the Apple apps (ADR 0018).\n"
        "#if canImport(SwiftUI)\n\n"
        "extension Acknowledgements {\n"
        "    static let swiftPackages: [Acknowledgement] = [\n"
        f"{entries(swift)}\n"
        "    ]\n\n"
        "    static let rustCrates: [Acknowledgement] = [\n"
        f"{entries(rust)}\n"
        "    ]\n\n"
        "    static let bundledScripts: [Acknowledgement] = [\n"
        f"{entries(BUNDLED_SCRIPTS)}\n"
        "    ]\n"
        "}\n"
        "#endif\n"
    )
    print(f"{OUTPUT}: {len(swift)} Swift packages, {len(rust)} Rust crates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
