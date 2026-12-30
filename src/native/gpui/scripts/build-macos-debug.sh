#!/bin/bash
# Package the ad-hoc signed viewer and its own updater, never the daemon.
set -euo pipefail
if [[ $(uname -s) != Darwin || $# != 1 || -z ${1:-} ]]; then
    echo "Run on macOS with one output directory argument." >&2
    exit 2
fi
: "${CARGO_TARGET_DIR:?Use the Cargo cache for this shell}"
mkdir -p "$1"
output="$(cd "$1" && pwd -P)"
if [[ -e "$output/Muster GPUI.app" ]]; then
    echo "Choose an output directory without an existing app." >&2
    exit 2
fi
cd "$(dirname "$0")/.."
version="${GPUI_VERSION:-0.1.$(git rev-list --count HEAD)}"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
bundle="$stage/Muster GPUI.app"
cargo +1.101.0 build --locked
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/zh-Hans.lproj"
cp "$CARGO_TARGET_DIR/debug/muster-gpui" "$bundle/Contents/MacOS/muster-gpui"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
 <key>CFBundleIdentifier</key><string>dev.linsheng.muster.gpui</string>
 <key>CFBundleExecutable</key><string>muster-gpui</string>
 <key>CFBundleName</key><string>Muster GPUI</string>
 <key>CFBundleLocalizations</key><array><string>en</string><string>zh-Hans</string></array>
 <key>CFBundleDevelopmentRegion</key><string>en</string>
 <key>CFBundleVersion</key><string>1</string>
 <key>CFBundleShortVersionString</key><string>0.1.0</string>
 <key>CFBundlePackageType</key><string>APPL</string>
 <key>LSMinimumSystemVersion</key><string>14.0</string>
 <key>NSHighResolutionCapable</key><true/>
 <key>NSMicrophoneUsageDescription</key>
 <string>Record audio when you choose Record. Transcribe adds the result to the open draft.</string>
 <key>NSSpeechRecognitionUsageDescription</key>
 <string>Transcribe recorded speech for the draft. Apple may process audio when offline recognition is unavailable for the selected language.</string>
 <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
cat > "$bundle/Contents/Resources/zh-Hans.lproj/InfoPlist.strings" <<'STRINGS'
"NSMicrophoneUsageDescription" = "点按录音后采集语音，点按转写后将识别结果追加到当前草稿。";
"NSSpeechRecognitionUsageDescription" = "将录音转写为草稿。所选语言不支持离线识别时，Apple 可能会处理音频。";
STRINGS
plutil -replace CFBundleShortVersionString -string "$version" "$bundle/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$bundle/Contents/Info.plist"
plutil -lint "$bundle/Contents/Info.plist" "$bundle/Contents/Resources/zh-Hans.lproj/InfoPlist.strings"
python3 scripts/pack-viewer.py "$bundle" "$version" "$output"
codesign --verify --deep --strict --verbose=2 "$output/Muster GPUI.app"
printf '%s\n' "$output/Muster GPUI.app"
