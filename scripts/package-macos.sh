#!/usr/bin/env bash
# Builds Yarumi Photo and puts yarumi-photo-<version>-macos-<arch>.dmg and .zip into dist/.
#
# Signing: without YARUMI_MAC_SIGN_IDENTITY the app is ad-hoc signed, and Gatekeeper refuses it on other Macs until it is
# allowed in System Settings > Privacy & Security. With a "Developer ID Application: ..." identity it is signed with the
# hardened runtime; notarizing (xcrun notarytool) needs your Apple account and is left to you.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)"
name="yarumi-photo-$version-macos-$(uname -m)"
app="$root/dist/Yarumi Photo.app"
identity="${YARUMI_MAC_SIGN_IDENTITY:--}"

cargo build --release --locked -p yarumi-photo --manifest-path "$root/Cargo.toml"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
bin="$app/Contents/MacOS/yarumi-photo"
cp "$root/target/release/yarumi-photo" "$bin"
python3 "$root/scripts/licenses.py"
cp "$root"/{LICENSE,README.md,CHANGELOG.md,THIRD_PARTY_NOTICES.md,THIRD_PARTY_LICENSES.html} "$app/Contents/Resources/"

set_dir="$(mktemp -d)/yarumi-photo.iconset"
mkdir -p "$set_dir"
for s in 16 32 128 256 512; do
    sips -z $s $s "$root/assets/icons/yarumi-photo-1024.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) "$root/assets/icons/yarumi-photo-1024.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$app/Contents/Resources/yarumi-photo.icns"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Yarumi Photo</string>
    <key>CFBundleDisplayName</key><string>Yarumi Photo</string>
    <key>CFBundleIdentifier</key><string>io.github.yarumi-creation.yarumi-photo</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleExecutable</key><string>yarumi-photo</string>
    <key>CFBundleIconFile</key><string>yarumi-photo</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.photography</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

if [ "$identity" = "-" ]; then
    codesign --force --sign - "$app"
else
    codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"

"$bin" --version
# Everything it links must belong to macOS.
if otool -L "$bin" | tail -n +2 | grep -vE '^\s+(/usr/lib/|/System/)'; then
    echo "The libraries above are not part of macOS" >&2
    exit 1
fi

cd "$root/dist"
ditto -c -k --keepParent "Yarumi Photo.app" "$name.zip"
stage="$(mktemp -d)"
cp -R "Yarumi Photo.app" "$stage/"
ln -s /Applications "$stage/Applications"
# Left to itself, hdiutil makes the image too small for the Intel app ("No space left on device").
size="$(($(du -skA "$stage" | cut -f1) / 1024 + 100))m"
hdiutil create -volname "Yarumi Photo" -srcfolder "$stage" -size "$size" -ov -format UDZO "$name.dmg" >/dev/null
rm -rf "Yarumi Photo.app"
ls -l "$name".*
