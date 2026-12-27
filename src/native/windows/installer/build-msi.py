"""Build one x64 WiX major upgrade from a verified Windows payload."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import uuid
import xml.etree.ElementTree as ET

WIX = "http://schemas.microsoft.com/wix/2006/wi"
UPGRADE = uuid.UUID("4a7eeb7d-76c7-4f19-9e56-0304154596a2")
# Read by the Shared Rust updater (desktop_update/msi.rs): the active product, and the enrolled account the services run for.
STATE_KEY = r"SOFTWARE\Muster\Installer"
NETWORK_SERVICE = "MusterNetwork"
STREAM_SERVICE = "MusterStream"
# The updater's test_updates.rs owns it (ADR 0021).
TEST_SWITCH = r"SOFTWARE\Muster\TestUpdates"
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


def installer_version(product, build):
    """Keep MSI ordering independent of the public patch label (ADR 0021)."""
    major, minor, _ = release_version(product)
    if not 1 <= build <= 65535:
        raise ValueError("Build number exceeds Windows Installer limits")
    return f"{major}.{minor}.{build}"


def identifier(name):
    return hashlib.sha256(name.casefold().encode()).hexdigest()[:32]


def component_guid(name):
    """Stable for a path (or an msi: name) across every release of the line."""
    return "{" + str(uuid.uuid5(UPGRADE, name.casefold())).upper() + "}"


def msi_name(version, configuration):
    release_version(version)
    if configuration not in ("Debug", "Release"):
        raise ValueError("Unsupported configuration")
    suffix = "-Debug" if configuration == "Debug" else ""
    return f"Muster-{version}{suffix}-x64.msi"


def digest(file):
    value = hashlib.sha256()
    with file.open("rb") as reader:
        for block in iter(lambda: reader.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def services(component, name):
    """WiX owns all three services. Only the enrolled account can request updates."""
    add = ET.SubElement
    if name == "muster-tun.exe":
        service = add(component, "ServiceInstall", Id="SNetwork", Name=NETWORK_SERVICE, DisplayName="Muster Network",
                      Type="ownProcess", Start="demand", ErrorControl="normal", Vital="yes",
                      Arguments="--service [MUSTERNODESID]")
        # The enrolled account may query and start the helper; only
        # administrators configure it.
        add(service, "PermissionEx", Sddl="D:P(A;;GA;;;SY)(A;;GA;;;BA)")
        add(component, "ServiceControl", Id="CNetwork", Name=NETWORK_SERVICE, Stop="both", Remove="both",
            Wait="yes")
    elif name == "muster-stream-host.exe":
        add(component, "ServiceInstall", Id="SStream", Name=STREAM_SERVICE, DisplayName="Muster Stream Host",
                     Type="ownProcess", Start="auto", ErrorControl="normal", Vital="yes",
                     Arguments="--service [MUSTERNODESID]")
        add(component, "ServiceControl", Id="CStream", Name=STREAM_SERVICE, Start="install", Stop="both",
            Remove="both", Wait="yes")
    elif name == "muster-update.exe":
        service = add(component, "ServiceInstall", Id="SUpdate", Name="MusterUpdate", DisplayName="Muster Update",
                      Type="ownProcess", Start="demand", ErrorControl="normal", Vital="yes")
        add(service, "PermissionEx", Sddl="D:P(A;;GA;;;SY)(A;;GA;;;BA)")
        add(component, "ServiceControl", Id="CUpdate", Name="MusterUpdate", Stop="both",
            Remove="uninstall", Wait="yes")


def package(stage, release, configuration="Release"):
    name = msi_name(release["version"], configuration)
    root = ET.Element("Wix", xmlns=WIX)
    add = ET.SubElement
    product = add(root, "Product", Id=component_guid("product:" + name), UpgradeCode=str(UPGRADE), Language="1033",
                  Manufacturer="Muster", Name="Muster", Version=release["version"])
    add(product, "Package", InstallerVersion="500", Compressed="yes", InstallScope="perMachine")
    add(product, "MediaTemplate", EmbedCab="yes", CompressionLevel="medium")
    # Removing the old product after InstallInitialize makes it part of rollback.
    add(product, "MajorUpgrade", Schedule="afterInstallInitialize",
        DowngradeErrorMessage="A newer version of Muster is already installed.")
    # FormattedSDDLText cannot expand MSI properties. Keep the static
    # protected ACLs above and grant only the enrolled SID at execution.
    sequence = add(product, "InstallExecuteSequence")
    previous = "InstallServices"
    service_acl = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;LCRP;;;[MUSTERNODESID])"
    for action, component, command in (
        ("SetStreamSid", "muster-stream-host.exe", '"[System64Folder]sc.exe" sidtype MusterStream unrestricted'),
        ("SetNetworkAcl", "muster-tun.exe", f'"[System64Folder]sc.exe" sdset {NETWORK_SERVICE} "{service_acl}"'),
        ("SetUpdateAcl", "muster-update.exe", f'"[System64Folder]sc.exe" sdset MusterUpdate "{service_acl}"'),
        ("SetCacheAcl", "msi:update-cache",
         '"[System64Folder]icacls.exe" "[UpdateCache]." /grant:r "*[MUSTERNODESID]:(OI)(CI)(RX)"'),
    ):
        add(product, "CustomAction", Id=action, Directory="System64Folder", ExeCommand=command,
            Execute="deferred", Impersonate="no", Return="check")
        add(sequence, "Custom", Action=action, After=previous).text = "$C" + identifier(component) + " = 3"
        previous = action
    # The app makes the administrator's switch for test versions (ADR 0021), not
    # this package. An upgrade keeps it; removing Muster removes it, so a later
    # installation starts with releases only. At the commit, because a cancelled
    # removal cannot bring it back.
    add(product, "CustomAction", Id="ForgetTestUpdates", Directory="System64Folder",
        ExeCommand=f'"[System64Folder]reg.exe" delete "HKLM\\{TEST_SWITCH}" /f /reg:64',
        Execute="commit", Impersonate="no", Return="ignore")
    add(sequence, "Custom", Action="ForgetTestUpdates", After="RemoveRegistryValues"
        ).text = 'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE'
    related = add(product, "Upgrade", Id=str(UPGRADE))
    add(related, "UpgradeVersion", Minimum=release["version"], Maximum=release["version"],
        IncludeMinimum="yes", IncludeMaximum="yes", OnlyDetect="yes", Property="MUSTERSAMEVERSION")
    add(product, "Condition", Message="Use a new version number for every build.").text = "Installed OR NOT MUSTERSAMEVERSION"
    node = add(product, "Property", Id="MUSTERNODESID", Secure="yes")
    add(node, "RegistrySearch", Id="NodeSid", Root="HKLM", Key=STATE_KEY, Name="NodeSid", Type="raw", Win64="yes")
    condition = add(product, "Condition",
                    Message="Set MUSTERNODESID to the security identifier of the enrolled Windows account.")
    condition.text = "Installed OR MUSTERNODESID"
    # Restart Manager closes what still holds a file the MSI replaces (the
    # browser host, the console worker, a CLI) instead of leaving the
    # replacement for a reboot.
    add(product, "Property", Id="MSIRMSHUTDOWN", Value="1")
    target = add(product, "Directory", Id="TARGETDIR", Name="SourceDir")
    add(target, "Directory", Id="System64Folder")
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
    for required in ("muster-tun.exe", "muster-stream-host.exe", "muster-stream-worker.exe", "muster-update.exe",
                     "musterd.exe", "muster_ffi.dll", "cli/muster.exe", BROWSER_MANIFEST):
        if required not in files:
            raise ValueError(f"Missing serviced component {required}")
    for name, expected in sorted(files.items()):
        if (not re.fullmatch(r"[a-zA-Z0-9_-]+(?:[./][a-zA-Z0-9_-]+)*", name)
                or name.casefold() in seen or name.split("/")[0].casefold() == "updatecache"):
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
          dict(Root="HKLM", Key=STATE_KEY, Name="ProductCode", Type="string", Value="[ProductCode]", KeyPath="yes"),
          dict(Root="HKLM", Key=STATE_KEY, Name="Configuration", Type="string", Value=configuration),
          dict(Root="HKLM", Key=STATE_KEY, Name="NodeSid", Type="string", Value="[MUSTERNODESID]"))
    cache = add(directories[PurePosixPath(".")], "Directory", Id="UpdateCache", Name="UpdateCache")
    protected = keyed("msi:update-cache", cache,
                      dict(Root="HKLM", Key=STATE_KEY, Name="Cache", Type="string", Value="[UpdateCache]", KeyPath="yes"))
    folder = add(protected, "CreateFolder")
    add(folder, "PermissionEx", Sddl="D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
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


def prepare(stage, version, configuration, runtime):
    """Add media and terminal dependencies. Local rebuilds may reuse those
    directories from a trusted install. Never reuse core or updater binaries."""
    release_version(version)
    payload = stage / "payload"
    external = ("muster-moonlight.exe", "muster-stream-host.exe", "Viewer-Notices.txt", "Sunshine")
    if runtime:
        source = runtime.resolve(strict=True)
        external += ("msys64", "Terminal-Runtime.txt")
    else:
        from terminal_runtime import stage_runtime
        source = Path(os.environ["MUSTER_WINDOWS_VIEWER"])
        terminal = stage / "terminal"
        terminal.mkdir()
        files, archives = stage_runtime(terminal)
        for item in files:
            (payload / item).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(terminal / item, payload / item)
        sources = stage / "sources"
        sources.mkdir()
        for path in (*archives, source / "Host-Sources.zip", source / "Viewer-Sources.zip"):
            shutil.copy2(path, sources)
    for name in external:
        path = source / name
        if path.is_dir():
            shutil.copytree(path, payload / name)
        else:
            shutil.copy2(path, payload / name)
    if not (payload / "Sunshine/assets/shaders").is_dir() or not (payload / "Sunshine/muster-stream-host.exe").is_file():
        raise ValueError("Incomplete Sunshine runtime")
    files, sizes = {}, {}
    for path in payload.rglob("*"):
        if path.is_file():
            key = path.relative_to(payload).as_posix()
            if path.suffix.lower() in (".exe", ".dll"):
                with path.open("rb") as image:
                    header = image.read(64)
                    image.seek(int.from_bytes(header[60:64], "little"))
                    if header[:2] != b"MZ" or image.read(6) != bytes.fromhex("504500006486"):
                        raise ValueError(f"Expected x64 PE image in {key}")
            files[key], sizes[key] = digest(path), path.stat().st_size
    release = dict(version=version, configuration=configuration, files=files, sizes=sizes)
    (stage / "release.json").write_text(json.dumps(release, indent=2), encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--wix", type=Path)
    parser.add_argument("--stage-only", action="store_true")
    parser.add_argument("--configuration", choices=("Debug", "Release"), required=True)
    parser.add_argument("--prepare", metavar="PRODUCT_VERSION")
    parser.add_argument("--build-number", type=int)
    parser.add_argument("--runtime", type=Path)
    args = parser.parse_args()
    if args.stage_only:
        if not args.prepare or args.runtime or args.wix or args.output:
            parser.error("--stage-only requires --prepare and a full source build")
    elif not args.output or not args.wix:
        parser.error("WiX compilation requires both --output and --wix")
    stage = args.stage.resolve(strict=True)
    if args.prepare:
        if args.build_number is None:
            parser.error("--prepare requires --build-number")
        version = installer_version(args.prepare, args.build_number)
        prepare(stage, version, args.configuration, args.runtime)
    release = json.loads((stage / "release.json").read_bytes())
    if release.get("configuration") != args.configuration:
        parser.error("stage and requested build configuration differ")
    product = package(stage, release, args.configuration)
    if args.stage_only:
        print(stage)
        return
    name = msi_name(release["version"], args.configuration)
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    tools = args.wix.resolve(strict=True)
    env = dict(os.environ, TEMP=str(out), TMP=str(out))
    ET.ElementTree(product).write(out / "Muster.wxs", encoding="utf-8", xml_declaration=True)
    subprocess.run([tools / "candle.exe", "-nologo", "-arch", "x64", "Muster.wxs"], cwd=out, env=env, check=True)
    subprocess.run([tools / "light.exe", "-nologo", "-pdbout", "Muster.wixpdb", "-out", name, "Muster.wixobj"],
                   cwd=out, env=env, check=True)
    if (stage / "sources").is_dir():
        shutil.copytree(stage / "sources", out / "sources")
    else:
        (out / "local-build.txt").write_text("Reused local runtime files. Do not publish.\n", encoding="utf-8")
    print(out / name)


if __name__ == "__main__":
    main()
