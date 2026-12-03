"""Author an x64 MSI and an optional MSP from extracted, operator-verified portable releases."""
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


def release_version(value):
    if not re.fullmatch(r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)", value, re.ASCII):
        raise ValueError("Expected a three-part release version")
    parts = tuple(map(int, value.split(".")))
    if any(n > limit for n, limit in zip(parts, (255, 255, 65535))):
        raise ValueError("Release version exceeds Windows Installer limits")
    return parts


def identifier(name):
    return hashlib.sha256(name.casefold().encode()).hexdigest()[:32]


def digest(file):
    value = hashlib.sha256()
    with file.open("rb") as reader:
        for block in iter(lambda: reader.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def package(stage, certificate, release):
    root = ET.Element("Wix", xmlns=WIX)
    add = ET.SubElement
    product = add(root, "Product", Id=PRODUCT, UpgradeCode=str(UPGRADE), Language="1033",
                  Manufacturer="Muster", Name="Muster", Version=release["version"])
    add(product, "Package", InstallerVersion="500", Compressed="yes", InstallScope="perMachine")
    add(product, "MediaTemplate", EmbedCab="yes", CompressionLevel="medium")
    certificates = add(product, "PatchCertificates")
    add(certificates, "DigitalCertificate", Id="MusterPublisher", SourceFile=str(certificate))
    target = add(product, "Directory", Id="TARGETDIR", Name="SourceDir")
    programs = add(target, "Directory", Id="ProgramFiles64Folder")
    app = add(programs, "Directory", Id="MusterRoot", Name="Muster")
    versions = add(app, "Directory", Id="Versions", Name="versions")
    directories = {PurePosixPath("."): add(versions, "Directory", Id="Managed", Name="managed")}
    feature = add(product, "Feature", Id="Muster", Title="Muster desktop", Level="1", Absent="disallow")
    seen = set()
    files = release["files"]
    sizes = release.get("sizes")
    if "Muster.exe" not in files or (sizes is not None and set(sizes) != set(files)):
        raise ValueError("Incomplete release manifest")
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
        component = add(directories[path.parent], "Component", Id="C" + key, Win64="yes",
                        Guid=str(uuid.uuid5(UPGRADE, name.casefold())))
        add(component, "File", Id="F" + key, Name=path.name, Source=str(source), KeyPath="yes")
        add(feature, "ComponentRef", Id="C" + key)
    return root


def patch(version, product):
    root = ET.Element("Wix", xmlns=WIX)
    add = ET.SubElement
    update = add(root, "Patch", AllowRemoval="no", Classification="Update",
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
    parser.add_argument("--baseline", type=Path, help="retained output directory for the original MSI")
    args = parser.parse_args()
    stage = args.stage.resolve(strict=True)
    certificate = args.certificate.resolve(strict=True)
    if certificate.suffix.lower() != ".cer":
        parser.error("supply the public DER code signing certificate (.cer)")
    release = json.loads((stage / "release.json").read_bytes())
    version = release["version"]
    current = release_version(version)
    product = package(stage, certificate, release)
    if args.baseline:
        baseline = args.baseline.resolve(strict=True)
        previous = json.loads((baseline / "baseline.json").read_bytes())
        if current <= release_version(previous["version"]):
            parser.error("the patch target must be newer than its baseline")
        if previous["certificate_sha256"] != digest(certificate):
            parser.error("signer rotation requires a separately authorized transition")
        if set(previous["files"]) - set(release["files"]):
            parser.error("removing components requires explicit migration authoring")
        symbols = (baseline / "Muster.wixpdb").resolve(strict=True)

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
        run("pyro", "release.wixmsp", "-out", f"Muster-{version}-x64.msp", "-t", "Base", "release.wixmst")
    record = dict(version=version, certificate_sha256=digest(certificate), files=sorted(release["files"]))
    (out / "baseline.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
