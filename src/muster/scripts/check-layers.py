#!/usr/bin/env python3
"""Checks that every crate of the workspace depends only on crates the layer
map allows (docs/MODULES.md §2). Dependency direction is architecture: the
foundation never reaches up, services never reach the OS adapters, the OS
adapters never reach the daemon or the client core. Run from src/muster:

    scripts/check-layers.py            # exit 1 on a violation
    scripts/check-layers.py --print    # also print the graph it read

Only `[dependencies]` and `[target.*.dependencies]` count: tests may use any
crate (dev-dependencies are integration fixtures, e.g. the relay).
"""

import re
import sys
from pathlib import Path

# The crates each crate may depend on. A crate missing here, or a dependency
# missing from its list, fails the check: extend the map (and MODULES.md)
# deliberately, not by accident.
ALLOWED = {
    # Foundation: no I/O, no runtime, no platform code.
    "muster-core": set(),
    "muster-proto": set(),
    "muster-paths": set(),
    # The display-string catalog and the process's display locale (ADR 0018).
    "muster-i18n": set(),
    "muster-local": set(),
    # Cua Driver's macOS Accessibility core (ADR 0024): upstream code that
    # knows nothing of Muster.
    "muster-cua-ax": set(),
    # File protection's rule model and decision (ADR 0023): pure, like the
    # trust model, so the app core and the extension's ABI share it.
    "muster-fileguard": set(),
    "muster-windows-tpm": {"muster-core"},
    # The Linux device key: TPM 2.0 commands over /dev/tpmrm0 (ADR 0003).
    "muster-linux-tpm": {"muster-core"},
    # Infrastructure: storage, transport, relay, push.
    "muster-store": {"muster-core"},
    "muster-rpc": {"muster-proto", "muster-core"},
    "muster-vnet": {"muster-windows-tpm", "muster-core", "muster-net", "muster-store"},
    "muster-net": {"muster-core", "muster-local"},
    "muster-relay": {"muster-core", "muster-net"},
    "muster-apns": set(),
    # Log upload: the device's uploader and the collector; signs with the
    # device key, so it reads identities from the foundation.
    "muster-logs": {"muster-core"},
    # Services (the integration layer): Agent Halo, terminals, the browser host.
    "muster-provider": set(),  # Owner-run provider bridge, ADR 0033.
    "muster-llm": set(),  # Model wire adapters and routing, ADR 0033.
    "muster-agent": {"muster-proto", "muster-core", "muster-i18n"},  # Keyed daemon text (ADR 0018).
    "muster-terminal": {"muster-proto", "muster-core"},
    "muster-browser": {"muster-local", "muster-paths"},
    # Display brightness rules (ADR 0017): pure, no I/O; device ids from the
    # foundation, display text from the caller.
    "muster-monitors": {"muster-core"},
    # The web window serves one foreign origin on a loopback port; it knows
    # nothing of Muster's own types.
    "muster-web": {"muster-local"},
    # Universal Control's portable input model, macOS key tables, validation,
    # rate limits and desk geometry (ADR 0017): pure policy, no OS calls; the
    # macOS shim and its adapter live in muster-platform. `wire` converts and
    # bounds the `desk.v1` frames (ADR 0017).
    "muster-desk": {"muster-core", "muster-proto"},
    # OS adapters: what only the operating system provides, behind traits.
    # The monitors helper and its client (ADR 0017) speak muster-monitors'
    # types; muster-monitors never depends back. The macOS input adapter
    # serves the desk engine (ADR 0017). The Windows secret file lives in a
    # private directory that muster-local creates.
    "muster-platform": {"muster-local", "muster-cua-ax", "muster-windows-tpm", "muster-linux-tpm", "muster-proto", "muster-agent", "muster-store", "muster-core", "muster-monitors", "muster-desk"},
    # Composition: the daemon and its command line.
    "muster-secure-surface": {"muster-local"},
    "musterd": {
        "muster-llm",
        "muster-secure-surface",
        "muster-local",
        "muster-acp",  # Native scheduler framing composed by the daemon bridge.
        "muster-browser",
        "muster-web",
        "muster-core",
        "muster-net",
        "muster-proto",
        "muster-store",
        "muster-rpc",
        "muster-terminal",
        "muster-agent",
        "muster-platform",
        "muster-paths",
        "muster-logs",  # The hourly log uploader the daemon composes (ADR 0022).
        "muster-monitors",  # The monitors actor's brightness rules (ADR 0017).
        "muster-desk",  # The desk.v1 service's codec, admission and engine (ADR 0017).
        "muster-i18n",  # The desk's update deferral and refusal text (ADRs 0018 and 0017).
    },
    # A client of the daemon's socket, like the command line: it serves an
    # external task scheduler's protocol and hands every turn to musterd.
    "muster-acp": {"muster-agent", "muster-proto", "muster-rpc"},
    "muster-cli": {"muster-local", "muster-proto", "muster-rpc", "muster-paths", "muster-browser", "muster-acp", "muster-core"},
    # Clients: the shells' core and its C ABI. app-core embeds the daemon on
    # phones (§3.3), so it may depend on musterd.
    "muster-app-core": {
        "muster-local",
        "muster-agent",
        "muster-proto",
        "muster-rpc",
        "musterd",
        "muster-terminal",
        "muster-core",
        "muster-net",
        "muster-fileguard",  # Validates the file protection draft (ADR 0023).
        "muster-i18n",  # ViewModel display strings (ADR 0018).
        "muster-desk",  # The draft's arrangement rules, public API only (ADR 0017).
        "muster-monitors",  # The displays' detail line and apply mode (ADR 0017).
    },
    "muster-ffi": {"muster-paths", "muster-app-core", "muster-terminal", "muster-i18n"},
    # The C ABI of the Endpoint Security system extension, a separate root
    # process (ADR 0023): its storage and the decision, nothing else.
    "muster-fileguard-ffi": {"muster-fileguard"},
}

SECTION = re.compile(r"^\[(?P<name>[^\]]+)\]\s*$")
PATH_DEP = re.compile(r'^\s*(?P<dep>[A-Za-z0-9_-]+)\s*=\s*\{[^}]*path\s*=\s*"\.\./(?P<crate>[^"/]+)"')


def dependencies(manifest: Path) -> set[str]:
    """Workspace crates named in the manifest's runtime dependency tables."""
    found = set()
    counting = False
    for line in manifest.read_text().splitlines():
        section = SECTION.match(line)
        if section:
            name = section.group("name").strip()
            counting = name == "dependencies" or (
                name.startswith("target.") and name.endswith(".dependencies")
            )
            continue
        if not counting:
            continue
        dep = PATH_DEP.match(line)
        if dep:
            found.add(dep.group("crate"))
    return found


def main() -> int:
    root = Path(__file__).resolve().parent.parent / "crates"
    graph = {}
    for manifest in sorted(root.glob("*/Cargo.toml")):
        graph[manifest.parent.name] = dependencies(manifest)
    problems = []
    for crate, deps in graph.items():
        if crate not in ALLOWED:
            problems.append(f"{crate}: not in the layer map (scripts/check-layers.py)")
            continue
        for dep in sorted(deps - ALLOWED[crate]):
            problems.append(f"{crate} -> {dep}: not allowed by the layer map")
    for crate in sorted(set(ALLOWED) - set(graph)):
        problems.append(f"{crate}: in the layer map but not in crates/")
    if "--print" in sys.argv[1:]:
        for crate, deps in graph.items():
            print(f"{crate}: {', '.join(sorted(deps)) or '-'}")
    for problem in problems:
        print(f"layers: {problem}", file=sys.stderr)
    if problems:
        return 1
    print(f"layers: {len(graph)} crates follow the layer map")
    return 0


if __name__ == "__main__":
    sys.exit(main())
