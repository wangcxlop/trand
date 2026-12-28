#!/bin/sh
# Local development bundle, signed ad hoc. No distribution identity required.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p trand-desktop
app="target/release/Trand.app"
mkdir -p "$app/Contents/MacOS"
cp target/release/trand-desktop "$app/Contents/MacOS/Trand"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>Trand</string>
    <key>CFBundleIdentifier</key><string>local.trand.desktop</string>
    <key>CFBundleName</key><string>Trand</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSCameraUsageDescription</key><string>扫描另一台设备上的 Trand 配对二维码。</string>
    <key>NSLocalNetworkUsageDescription</key><string>与同一局域网内受邀的设备互发文字和文件。</string>
</dict>
</plist>
PLIST
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' crates/trand-desktop/Cargo.toml)
/usr/libexec/PlistBuddy -c "Add :CFBundleShortVersionString string $version" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleVersion string $version" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
