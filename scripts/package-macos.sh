#!/bin/bash
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$task_root"
cargo build --frozen --release --workspace --bins
task_app="$task_root/dist/NSUI for Mac.app"
if test -d "$task_app" && test -d "$task_app/Contents/Resources/tools/native"; then
    # Preserve the previous local C/C++-based bundle and keep it out of the new app.
    task_backup="$task_root/dist/NSUI legacy backup $(date +%Y%m%d%H%M%S).app"
    mv "$task_app" "$task_backup"
fi
mkdir -p "$task_app/Contents/MacOS" "$task_app/Contents/Resources/notices"
cp target/release/nsui "$task_app/Contents/MacOS/nsui.next"
mv -f "$task_app/Contents/MacOS/nsui.next" "$task_app/Contents/MacOS/nsui"
ditto assets "$task_app/Contents/Resources/assets"
if test -d notices; then ditto notices "$task_app/Contents/Resources/notices"; fi
cp README.md "$task_app/Contents/Resources/README.md"
cp reverse-engineering/provenance.json "$task_app/Contents/Resources/provenance.json"
cat > "$task_app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>nsui</string>
  <key>CFBundleIdentifier</key><string>local.nsui.rust</string>
  <key>CFBundleName</key><string>NSUI for Mac</string>
  <key>CFBundleDisplayName</key><string>NSUI for Mac</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.2.1</string>
  <key>CFBundleVersion</key><string>3</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$task_app"
codesign --verify --deep --strict "$task_app"
"$task_app/Contents/MacOS/nsui" doctor
printf '\nPackaged %s\n' "$task_app"
