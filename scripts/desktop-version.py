"""Resolve the integration commit's desktop version and stamp release project files."""
import argparse
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
# "Release record" below means that version's section in docs/RELEASES.md.
ANCHOR = "83af86ad489cdd4915827cfa1ba285f0f75bcb6d"  # First-parent integration of 1.2.0 (139).
MAIN_BASE = "fa0922ca08b5a0785102b9ff32c9b4e0e81db88e"  # Main baseline when the integration PR was prepared.
MAIN_BASE_DISTANCE = 24  # Continue the refactor release sequence (ADR 0021).
PRE_150 = "94f9cdeb5dc7775b4e57a0b7df9e4623aae4e7a7"  # Parent of the 1.5.0 integration (the 1.5.0 release record).
PRE_160 = "1e42c76f4e3cf1c1169f32a9b8f3d96653c8d436"  # Parent of the 1.6.0 integration on main (the 1.6.0 release record).
PRE_161 = "8e561a11db6a21eacc7b079180ecc26aeb422b85"  # Parent of the 1.6.1 integration on main (the 1.6.1 release record).
PRE_170 = "8d2b4d84e3239b97e7de9ee6ec8cdc0dc74d052e"  # Parent of the 1.7.0 integration on main (the 1.7.0 release record).
PRE_171 = "50c5f81cc707a9c34fcc5155da574aea6523cae7"  # Parent of the 1.7.1 integration on main (the 1.7.1 release record).
PRE_172 = "1fb33727374901f4e4383c98737c745b712a3da4"  # Parent of the 1.7.2 integration (the 1.7.2 release record).
PRE_180 = "82a1cf19dafd5f272d0b2a31734cdbd0dc9769be"  # Parent of 1.8.0 (the 1.8.0 release record).
PRE_181 = "d8966da22195765d916f0fffa53ccd4d08af7ac2"  # Parent of 1.8.1 (the 1.8.1 release record).
PRE_182 = "6f4cfc2612f18f7ad230c04bc70ab917f63834c6"  # Parent of 1.8.2 (the 1.8.2 release record).
PRE_183 = "f5ebc1f1698c09a9704af76d3841c7a06cf803d6"  # Parent of 1.8.3 (the 1.8.3 release record).
PRE_190 = "469f9332782070fd2d9f7288ea4d94019c337c5c"  # Parent of 1.9.0 (the 1.9.0 release record).
PRE_191 = "e6b60aeffbcfccf7a64aaea88522e4a4c5abdf14"  # Parent of 1.9.1 (the 1.9.1 release record).
PRE_192 = "3cb5792e8fdcc1904537f8c82fbc505397b67632"  # Parent of 1.9.2 (the 1.9.2 release record, moved for the HarmonyOS link fix).
PRE_193 = "c60ed842f5fac1150d708851518756679e53eb98"  # Parent of 1.9.3 (the 1.9.3 release record).
PRE_194 = "040310fc411eb2fdfa0594ad57cd35a302c06d2c"  # Parent of the 1.9.4 version stamp.
# The correction applies after this commit, without renumbering prior builds.
PRE_194_RESTAMP = "a44b01b4a77c260e281e0ccd02bc587ec62148bc"
PRE_195 = "b4dd6da4e63b81c86f6959ff2383b2da817c7bd2"  # Parent of the 1.9.5 version stamp.
PRE_196 = "04b7192f95cf4fcb230c5e6a3eb2d1bb5fe298dc"  # Parent of the 1.9.6 integration.
PRE_197 = "253f2a9e51727dabf673014d7f2a98d7c7601a57"  # Parent of the 1.9.7 integration.
# The 1.9.7 tag spent build 335 before the branch merged into main.
INTEGRATION_197 = "341848edaff0e0cb29b0ad5f3ef69f46eac82e11"
PRE_26_12_13 = "541f932921e381f3508f88943511c667bab8d32e"  # Parent of the 26.12.13 integration.
PRE_26_12_24 = "2ead3455304b99843e48d7e5b572a0bfda8fa56d"  # Parent of the 26.12.24 integration.
# Newest first. New milestones hold their product label until explicitly changed.
PRE_26_12_25 = "9eed53ad7e3d65cd035bbf3f7d6433bafa98d167"  # Parent of the 26.12.25 integration.

PRE_26_12_26 = "c9550d861e89c8be5726a3ed91eaf169b63fffc3"  # First candidate above stable 26.12.25.

PRE_26_12_27 = "c08b8da7a750011dd69f614a13d2540b0924127e"  # Private Mac validation used build 374.

PRE_26_12_28 = "66e45607fc429a98ebf5e5bf9a9202be5e4989c0"  # Private Mac verification used builds through 397.

MILESTONES = ((PRE_26_12_28, "26.12.28"), (PRE_26_12_27, "26.12.27"), (PRE_26_12_26, "26.12.26"), (PRE_26_12_25, "26.12.25"), (PRE_26_12_24, "26.12.24"), (PRE_26_12_13, "26.12.13"), (PRE_197, 197), (PRE_196, 196), (PRE_195, 195), (PRE_194_RESTAMP, 194))
HISTORICAL_MILESTONES = ((PRE_194, 194), (PRE_193, 193), (PRE_192, 192), (PRE_191, 191), (PRE_190, 190), (PRE_183, 183), (PRE_182, 182), (PRE_181, 181), (PRE_180, 180), (PRE_172, 172), (PRE_171, 171), (PRE_170, 170), (PRE_161, 161), (PRE_160, 160), (PRE_150, 150))
APPLE = Path("src/native/apple/MusterApp")
# Builds spent on Windows test versions, on whichever branch (ADR 0021).
TEST_VERSIONS = Path("src/muster/deploy/desktop/test-versions.txt")


def version_string(number):
    # Keep explicit multi-digit labels independent of the old decimal counter.
    if isinstance(number, str):
        return number
    major, digits = divmod(number, 100)
    minor, patch = divmod(digits, 10)
    return f"{major}.{minor}.{patch}"


def product_number(history, distance, step):
    for baseline, number in MILESTONES:
        if baseline in history and history.index(baseline) + step > 0:
            return number
    for baseline, number in HISTORICAL_MILESTONES:
        if baseline in history:
            since_baseline = history.index(baseline) + step
            if since_baseline > 0:
                return number + since_baseline - 1
    return 120 + distance + step


# The release record and the subsequent add-on changed no app binaries.
RECORD_26_12_25 = "43158d9b833ece7627cc608aaf8a1931897bb540"
PRE_FIX_26_12_25 = "194e409592e987e2f7ee3ee4ae34ec14e6e61c48"
PRE_STABLE_26_12_26 = "4f56413afacb3a04b5fb78dbe96a3392de13780d"


# Private AX, delivery and focus verification on this line used builds through 382.
PRE_STABLE_26_12_27 = "2fc2981b5e5e309be006000a8db91f38c4cede8c"


def build_number(history, distance, step):
    if PRE_26_12_28 in history:
        since = history.index(PRE_26_12_28) + step
        if since > 0:
            return 397 + since
    if PRE_STABLE_26_12_27 in history:
        since = history.index(PRE_STABLE_26_12_27) + step
        if since > 0:
            return 382 + since
    if PRE_26_12_27 in history:
        since = history.index(PRE_26_12_27) + step
        if since > 0:
            return 374 + since
    # Private Mac candidates and the iOS OTA already used builds through 370.
    if PRE_STABLE_26_12_26 in history:
        since = history.index(PRE_STABLE_26_12_26) + step
        if since > 0:
            return 370 + since
    for baseline in (PRE_FIX_26_12_25, RECORD_26_12_25):
        if baseline in history:
            return 360 + history.index(baseline) + step
    # Build 344 was installed for validation before the 26.12.13 integration.
    if PRE_26_12_13 in history:
        since = history.index(PRE_26_12_13) + step
        if since > 0:
            return 344 + since
    if INTEGRATION_197 in history:
        return 336 + history.index(INTEGRATION_197) + step
    return 139 + distance + step


def last_test_build(text):
    versions = (line.partition("#")[0].split() for line in text.splitlines())
    return max((int(line[0].split(".")[2]) for line in versions if line), default=0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--stamp-next", action="store_true", help="prepare metadata for the next commit")
    mode.add_argument("--build-number", action="store_true", help="print the shared Apple and Windows build number")
    mode.add_argument("--check", action="store_true", help="verify metadata at HEAD")
    args = parser.parse_args()
    def git(*arguments):
        return subprocess.check_output(["git", *arguments], cwd=ROOT, text=True).strip()
    anchor = git("rev-parse", "--verify", ANCHOR + "^{commit}")
    history = git("rev-list", "--first-parent", "HEAD").splitlines()
    if anchor in history:
        distance = history.index(anchor)
    elif MAIN_BASE in history and subprocess.run(
        ["git", "merge-base", "--is-ancestor", anchor, "HEAD"], cwd=ROOT
    ).returncode == 0:
        distance = MAIN_BASE_DISTANCE + history.index(MAIN_BASE)
    else:
        parser.error("no integrated desktop release anchor in this history")
    step = int(args.stamp_next)
    build = build_number(history, distance, step)
    version = version_string(product_number(history, distance, step))
    if args.stamp_next or args.check:
        spent = last_test_build((ROOT / TEST_VERSIONS).read_text(encoding="utf-8"))
        if build <= spent:
            parser.error(f"build {build} is not above test build {spent}: PCs on that test version would not take it. "
                         f"Add a baseline to build_number that continues above {spent}")
        fields = {
            Path("src/native/windows/Muster.csproj"): [
                (r"(<Version>)[\d.]+(</Version>)", version, 1),
                (r"(<MusterBuildNumber>)\d+(</MusterBuildNumber>)", build, 1)],
            APPLE / "project.yml": [(r'(MARKETING_VERSION: ")[\d.]+(")', version, 1),
                                    (r'(CURRENT_PROJECT_VERSION: ")\d+(")', build, 1)],
            APPLE / "Muster.xcodeproj/project.pbxproj": [
                (r"(MARKETING_VERSION = )[\d.]+(;)", version, 2),
                (r"(CURRENT_PROJECT_VERSION = )\d+(;)", build, 2)],
        }
        changes = {}
        for path, settings in fields.items():
            original = (ROOT / path).read_bytes()
            data = original
            for pattern, value, expected in settings:
                def replacement(match):
                    return match[1] + str(value).encode() + match[2]
                data, count = re.subn(pattern.encode(), replacement, data)
                if count != expected:
                    parser.error(f"unexpected number of version fields in {path}")
            if data != original:
                changes[path] = data
        if changes and args.check:
            parser.error("version metadata is stale in " + ", ".join(map(str, changes)))
        for path, data in changes.items():
            (ROOT / path).write_bytes(data)
    print(build if args.build_number else version)


if __name__ == "__main__":
    main()
