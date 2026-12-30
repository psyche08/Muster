#!/bin/bash
# Build a standalone, ad-hoc signed GPUI debug app with microphone and Speech usage strings.
set -euo pipefail
if [[ $(uname -s) != Darwin || $# != 1 || -z ${1:-} ]]; then
    echo "Run on macOS with one output directory argument." >&2
    exit 2
fi
: "${CARGO_TARGET_DIR:?Use the Cargo cache for this shell}"
mkdir -p "$1"
bundle="$(cd "$1" && pwd -P)/Muster GPUI.app"
if [[ -e "$bundle" ]] && [[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$bundle/Contents/Info.plist" 2>/dev/null || true)" != dev.linsheng.muster.gpui ]]; then
    echo "Choose a directory without an unrelated app." >&2
    exit 2
fi
cd "$(dirname "$0")/.."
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
plutil -lint "$bundle/Contents/Info.plist" "$bundle/Contents/Resources/zh-Hans.lproj/InfoPlist.strings"
codesign --force --sign - --timestamp=none "$bundle"
codesign --verify --strict --verbose=2 "$bundle"
printf '%s\n' "$bundle"
