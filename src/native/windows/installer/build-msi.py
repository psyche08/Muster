"""Author an x64 MSI and an optional MSP from extracted, operator-verified portable releases.

The MSI is the servicing baseline (ADR 0360, ADR 0418): its MsiPatchCertificate
table lets a standard user apply patches signed with the registered publisher
certificate. Every release built with --baseline yields a cumulative MSP from
that baseline. Both outputs are unsigned; the release signing provider signs
them, and msi-feed.py publishes the signed patches in the updater's feed.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import uuid
import xml.etree.ElementTree as ET

WIX = "http://schemas.microsoft.com/wix/2006/wi"
PRODUCT = "{85A4C336-C706-4CBC-A475-2E29F27B938B}"
UPGRADE = uuid.UUID("4a7eeb7d-76c7-4f19-9e56-0304154596a2")
# Read by the Shared Rust updater (desktop_update/msi.rs): the baseline its
# patches target, and the enrolled account the services run for.
STATE_KEY = r"SOFTWARE\Muster\Installer"
NETWORK_SERVICE = "MusterNetwork"
STREAM_SERVICE = "MusterStream"
BROWSER_HOST = r"SOFTWARE\Google\Chrome\NativeMessagingHosts\dev.linsheng.muster.browser"
BROWSER_MANIFEST = "dev.linsheng.muster.browser.json"
# Marks the Start menu shortcut's component installed for a user (ICE43).
SHORTCUT_KEY = r"Software\Muster\Installer"


def release_version(value):
    if not re.fullmatch(r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)", value, re.ASCII):
        raise ValueError("Expected a three-part release version")
    parts = tuple(map(int, value.split(".")))
    if any(n > limit for n, limit in zip(parts, (255, 255, 65535))):
        raise ValueError("Release version exceeds Windows Installer limits")
    return parts


def identifier(name):
    return hashlib.sha256(name.casefold().encode()).hexdigest()[:32]


def component_guid(name):
    """Stable for a path (or an msi: name) across every release of the line."""
    return "{" + str(uuid.uuid5(UPGRADE, name.casefold())).upper() + "}"


def patch_name(version, baseline):
    """The name the updater expects in the feed (msi.rs patch_file_name)."""
    return f"Muster-{version}-from-{baseline}-x64.msp"


def digest(file):
    value = hashlib.sha256()
    with file.open("rb") as reader:
        for block in iter(lambda: reader.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def services(component, name):
    """Windows Installer owns the protected services at the stable path, so a
    patch stops and restarts them with its own elevation; nothing is
    re-registered per release. Mirrors Apply-Update.ps1's registration."""
    add = ET.SubElement
    if name == "muster-tun.exe":
        service = add(component, "ServiceInstall", Id="SNetwork", Name=NETWORK_SERVICE, DisplayName="Muster Network",
                      Type="ownProcess", Start="demand", ErrorControl="normal", Vital="yes",
                      Arguments="--service [MUSTERNODESID]")
        # The enrolled account may query and start the helper; only
        # administrators configure it.
        add(service, "PermissionEx", Sddl="D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;LCRP;;;[MUSTERNODESID])")
        add(component, "ServiceControl", Id="CNetwork", Name=NETWORK_SERVICE, Stop="both", Remove="uninstall",
            Wait="yes")
    elif name == "muster-stream-host.exe":
        # Install-MsiChannel.ps1 gives it an unrestricted service SID (the
        # worker task grants its run right to that SID), as Apply-Update.ps1
        # does: WiX warns that MsiServiceConfig may not work, and the util
        # extension's ServiceConfig sets only failure actions. A patch
        # reconfigures an existing service without touching its SID type.
        add(component, "ServiceInstall", Id="SStream", Name=STREAM_SERVICE, DisplayName="Muster Stream Host",
            Type="ownProcess", Start="auto", ErrorControl="normal", Vital="yes",
            Arguments="--service [MUSTERNODESID]")
        add(component, "ServiceControl", Id="CStream", Name=STREAM_SERVICE, Start="install", Stop="both",
            Remove="uninstall", Wait="yes")


def package(stage, certificate, release, baseline=None):
    """baseline: the version of the MSI this release's patch targets; a
    baseline build passes None and records its own version."""
    root = ET.Element("Wix", xmlns=WIX)
    add = ET.SubElement
    product = add(root, "Product", Id=PRODUCT, UpgradeCode=str(UPGRADE), Language="1033",
                  Manufacturer="Muster", Name="Muster", Version=release["version"])
    add(product, "Package", InstallerVersion="500", Compressed="yes", InstallScope="perMachine")
    add(product, "MediaTemplate", EmbedCab="yes", CompressionLevel="medium")
    certificates = add(product, "PatchCertificates")
    add(certificates, "DigitalCertificate", Id="MusterPublisher", SourceFile=str(certificate))
    # Constant across the servicing line: a patch never changes it.
    add(product, "Property", Id="MUSTERBASELINE", Value=baseline or release["version"])
    # The enrolled account: required once, then read back for every patch.
    node = add(product, "Property", Id="MUSTERNODESID", Secure="yes")
    add(node, "RegistrySearch", Id="NodeSid", Root="HKLM", Key=STATE_KEY, Name="NodeSid", Type="raw", Win64="yes")
    condition = add(product, "Condition",
                    Message="Set MUSTERNODESID to the security identifier of the enrolled Windows account.")
    condition.text = "Installed OR MUSTERNODESID"
    # Restart Manager closes what still holds a file the patch replaces (the
    # browser host, the console worker, a CLI) instead of leaving the
    # replacement for a reboot.
    add(product, "Property", Id="MSIRMSHUTDOWN", Value="1")
    target = add(product, "Directory", Id="TARGETDIR", Name="SourceDir")
    programs = add(target, "Directory", Id="ProgramFiles64Folder")
    app = add(programs, "Directory", Id="MusterRoot", Name="Muster")
    versions = add(app, "Directory", Id="Versions", Name="versions")
    directories = {PurePosixPath("."): add(versions, "Directory", Id="Managed", Name="managed")}
    menu = add(target, "Directory", Id="ProgramMenuFolder")
    feature = add(product, "Feature", Id="Muster", Title="Muster desktop", Level="1", Absent="disallow")
    seen = set()
    files = release["files"]
    sizes = release.get("sizes")
    if "Muster.exe" not in files or (sizes is not None and set(sizes) != set(files)):
        raise ValueError("Incomplete release manifest")
    for required in ("muster-tun.exe", "muster-stream-host.exe", BROWSER_MANIFEST):
        if required not in files:
            raise ValueError(f"Missing serviced component {required}")
    for name, expected in sorted(files.items()):
        if not re.fullmatch(r"[a-zA-Z0-9_-]+(?:[./][a-zA-Z0-9_-]+)*", name) or name.casefold() in seen:
            raise ValueError(f"Invalid or duplicate release path: {name}")
        seen.add(name.casefold())
        path = PurePosixPath(name)
        source = (stage / "payload" / path).resolve(strict=True)
        source.relative_to((stage / "payload").resolve())
        if (sizes is not None and source.stat().st_size != sizes[name]) or digest(source) != expected.lower():
            raise ValueError(f"Package verification failed: {name}")
        for folder in reversed(path.parents):
            if folder not in directories:
                directories[folder] = add(directories[folder.parent], "Directory",
                                          Id="D" + identifier(folder.as_posix()), Name=folder.name)
        key = identifier(name)
        component = add(directories[path.parent], "Component", Id="C" + key, Win64="yes", Guid=component_guid(name))
        add(component, "File", Id="F" + key, Name=path.name, Source=str(source), KeyPath="yes")
        services(component, name)
        if name == BROWSER_MANIFEST:
            # Chrome reads machine registrations; the manifest names its host
            # beside it. In the manifest's component, so the path refers to
            # a file installed with it (ICE69).
            add(component, "RegistryValue", Root="HKLM", Key=BROWSER_HOST, Type="string", Value=f"[#F{key}]")
        add(feature, "ComponentRef", Id="C" + key)

    def keyed(name, directory, *values):
        component = add(directory, "Component", Id="C" + identifier(name), Win64="yes", Guid=component_guid(name))
        for value in values:
            add(component, "RegistryValue", **value)
        add(feature, "ComponentRef", Id="C" + identifier(name))
        return component

    keyed("msi:installer-state", directories[PurePosixPath(".")],
          dict(Root="HKLM", Key=STATE_KEY, Name="Baseline", Type="string", Value="[MUSTERBASELINE]", KeyPath="yes"),
          dict(Root="HKLM", Key=STATE_KEY, Name="NodeSid", Type="string", Value="[MUSTERNODESID]"))
    # With ALLUSERS=1 the shortcut lands in the all-users Start menu, but ICE43
    # and ICE57 count a non-advertised shortcut as per-user data: its component
    # holds nothing else and is keyed by an HKCU value (the usual WiX
    # pattern). The target names the directory, not Muster.exe's file key, so
    # it does not reach into another component (ICE69).
    shortcut = keyed("msi:start-menu-shortcut", menu,
                     dict(Root="HKCU", Key=SHORTCUT_KEY, Name="StartMenuShortcut", Type="integer", Value="1",
                          KeyPath="yes"))
    add(shortcut, "Shortcut", Id="MusterShortcut", Directory="ProgramMenuFolder", Name="Muster",
        Target="[Managed]Muster.exe", WorkingDirectory="Managed")
    return root


def patch(version, product):
    root = ET.Element("Wix", xmlns=WIX)
    add = ET.SubElement
    # Every patch targets the baseline MSI and changes ProductVersion. Without
    # MinorUpdateTargetRTM, Windows Installer would validate the next
    # cumulative patch against the version the previous one installed, and
    # refuse it.
    update = add(root, "Patch", AllowRemoval="no", Classification="Update", MinorUpdateTargetRTM="yes",
                 Description="Muster desktop update", DisplayName=f"Muster {version}", Manufacturer="Muster")
    media = add(update, "Media", Id="5000", Cabinet="patch.cab")
    add(media, "PatchBaseline", Id="Base")
    family = add(update, "PatchFamily", Id="MusterDesktopX64", ProductCode=PRODUCT,
                 Version=version + ".0", Supersede="yes")
    add(family, "PropertyRef", Id="ProductVersion")
    add(family, "FeatureRef", Id="Muster")
    for component in product.iter("Component"):
        add(family, "ComponentRef", Id=component.attrib["Id"])
    for directory in product.iter("Directory"):
        add(family, "DirectoryRef", Id=directory.attrib["Id"])
    return root


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("stage", "certificate", "output", "wix"):
        parser.add_argument("--" + option, required=True, type=Path)
    parser.add_argument("--baseline", type=Path, help="retained output directory of the baseline MSI build")
    args = parser.parse_args()
    stage = args.stage.resolve(strict=True)
    certificate = args.certificate.resolve(strict=True)
    if certificate.suffix.lower() != ".cer":
        parser.error("supply the public DER code signing certificate (.cer)")
    release = json.loads((stage / "release.json").read_bytes())
    version = release["version"]
    current = release_version(version)
    baseline_version = None
    if args.baseline:
        baseline = args.baseline.resolve(strict=True)
        previous = json.loads((baseline / "baseline.json").read_bytes())
        # Patches all target the MSI an administrator installed; a patch build
        # is never the baseline of another patch.
        if previous.get("kind", "baseline") != "baseline":
            parser.error("--baseline must name the output of a baseline MSI build")
        baseline_version = previous["version"]
        if current <= release_version(baseline_version):
            parser.error("the patch target must be newer than its baseline")
        if previous["certificate_sha256"] != digest(certificate):
            parser.error("signer rotation requires a separately authorized transition")
        if set(previous["files"]) - set(release["files"]):
            parser.error("removing components requires explicit migration authoring")
        symbols = (baseline / "Muster.wixpdb").resolve(strict=True)
    product = package(stage, certificate, release, baseline_version)

    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    tools = args.wix.resolve(strict=True)
    env = dict(os.environ, TEMP=str(out), TMP=str(out))

    def run(tool, *arguments):
        subprocess.run([tools / (tool + ".exe"), "-nologo", *arguments], cwd=out, env=env, check=True)

    def compile_xml(root, name):
        ET.ElementTree(root).write(out / (name + ".wxs"), encoding="utf-8", xml_declaration=True)
        run("candle", "-arch", "x64", name + ".wxs")

    compile_xml(product, "Muster")
    run("light", "-pdbout", "Muster.wixpdb", "-out", f"Muster-{version}-x64.msi", "Muster.wixobj")
    if args.baseline:
        run("torch", "-p", "-xi", symbols, "Muster.wixpdb", "-out", "release.wixmst")
        compile_xml(patch(version, product), "Patch")
        run("light", "-out", "release.wixmsp", "Patch.wixobj")
        run("pyro", "release.wixmsp", "-out", patch_name(version, baseline_version), "-t", "Base", "release.wixmst")
    record = dict(version=version, kind="patch" if args.baseline else "baseline",
                  baseline=baseline_version or version, certificate_sha256=digest(certificate),
                  files=sorted(release["files"]))
    (out / "baseline.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
