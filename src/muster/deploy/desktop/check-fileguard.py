#!/usr/bin/env python3
"""Checks that a Muster.app carries the file protection system extension
(ADR 0378, ADR 0501), signed so that macOS will install and run it.

    check-fileguard.py Muster.app          # a built bundle
    check-fileguard.py Muster-osx-arm64-Portable.zip

It refuses a bundle whose extension is missing, whose signature does not
verify, that lacks the Endpoint Security entitlement or its provisioning
profile, or whose app may not install system extensions. A zip is checked
as Velopack packed it, so the re-signed bundle is what is checked.
"""

import plistlib
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

EXTENSION = "Contents/Library/SystemExtensions/dev.linsheng.muster.fileguard.systemextension"


def fail(message: str) -> None:
    sys.exit(f"file protection: {message}")


def entitlements(path: Path) -> dict:
    out = subprocess.run(
        ["codesign", "-d", "--entitlements", "-", "--xml", str(path)],
        capture_output=True,
        check=False,
    )
    if out.returncode != 0 or not out.stdout.strip():
        return {}
    return plistlib.loads(out.stdout)


def check(app: Path) -> None:
    extension = app / EXTENSION
    if not extension.is_dir():
        fail(f"{extension} is missing: build the MusterMacFileGuard scheme with MUSTER_FILEGUARD=YES")
    for code in (extension, app):
        verify = subprocess.run(
            ["codesign", "--verify", "--strict", str(code)], capture_output=True, text=True
        )
        if verify.returncode != 0:
            fail(f"{code.name} does not verify: {verify.stderr.strip()}")
    if not (extension / "Contents/embedded.provisionprofile").is_file():
        fail("the extension carries no provisioning profile")
    if entitlements(extension).get("com.apple.developer.endpoint-security.client") is not True:
        fail("the extension lacks the Endpoint Security entitlement")
    if entitlements(app).get("com.apple.developer.system-extension.install") is not True:
        fail("Muster.app lacks com.apple.developer.system-extension.install")
    print(f"file protection extension verified in {app}")


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit("usage: check-fileguard.py Muster.app|Portable.zip")
    target = Path(sys.argv[1])
    if target.suffix != ".zip":
        check(target)
        return
    with tempfile.TemporaryDirectory() as scratch:
        # ditto keeps the symlinks and extended attributes a signature needs.
        subprocess.run(["ditto", "-x", "-k", str(target), scratch], check=True)
        apps = list(Path(scratch).glob("*.app"))
        if len(apps) != 1:
            fail(f"{target} holds {len(apps)} apps")
        check(apps[0])


if __name__ == "__main__":
    main()
