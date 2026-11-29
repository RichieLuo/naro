#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
if [ "$(uname -s)" != Darwin ]; then
    printf '%s\n' 'Build the Naro macOS package on macOS.' >&2
    exit 1
fi

metadata=$(cargo metadata --locked --no-deps --format-version 1)
version=$(printf '%s' "$metadata" | plutil -extract packages.0.version raw -o - -- -)
target_dir=$(printf '%s' "$metadata" | plutil -extract target_directory raw -o - -- -)
cargo build --release --locked
executable="$target_dir/release/narolink"
architecture=$(lipo -archs "$executable")
architecture=$(printf '%s' "$architecture" | tr ' ' '-')
archive="$PWD/dist/Naro-$version-macOS-$architecture.zip"
installer="$PWD/dist/Naro-$version-macOS-$architecture.dmg"
bundle_version=${version%%-*}

mkdir -p dist
staging=$(mktemp -d "$PWD/dist/.naro-package.XXXXXX")
trap 'rm -rf "$staging"' EXIT
app="$staging/Naro.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$executable" "$app/Contents/MacOS/narolink"
install -m 644 assets/narolink.icns "$app/Contents/Resources/Naro.icns"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDisplayName</key>
    <string>Naro</string>
    <key>CFBundleName</key>
    <string>Naro</string>
    <key>CFBundleIdentifier</key>
    <string>chat.bato.narolink</string>
    <key>CFBundleExecutable</key>
    <string>narolink</string>
    <key>CFBundleIconFile</key>
    <string>Naro.icns</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$bundle_version</string>
    <key>CFBundleVersion</key>
    <string>$bundle_version</string>
    <key>LSEnvironment</key>
    <dict>
        <key>PATH</key>
        <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
    </dict>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF

plutil -lint "$app/Contents/Info.plist"
signing_identity=${NAROLINK_MACOS_SIGN_IDENTITY:-$(git config --local --get narolink.macosSigningIdentity 2>/dev/null || true)}
notary_profile=${NAROLINK_MACOS_NOTARY_PROFILE:-}
if [ -n "$notary_profile" ]; then
    if [ -z "$signing_identity" ] || [ "$signing_identity" = - ]; then
        printf '%s\n' 'Set a Developer ID Application signing identity for notarization.' >&2
        exit 1
    fi
    codesign --force --options runtime --timestamp --sign "$signing_identity" "$app"
elif [ -n "$signing_identity" ] && [ "$signing_identity" != - ]; then
    codesign --force --sign "$signing_identity" "$app"
else
    codesign --force --sign - --timestamp=none "$app"
fi
codesign --verify --strict "$app"
ditto -c -k --norsrc --keepParent "$app" "$staging/Naro.zip"
if [ -n "$notary_profile" ]; then
    xcrun notarytool submit "$staging/Naro.zip" --keychain-profile "$notary_profile" --wait
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    rm "$staging/Naro.zip"
    ditto -c -k --sequesterRsrc --keepParent "$app" "$staging/Naro.zip"
    ditto -x -k "$staging/Naro.zip" "$staging/notarized"
    xcrun stapler validate "$staging/notarized/Naro.app"
fi
# Keep the ZIP for Naro's signed in-app updater; the DMG is the installer.
mkdir -p "$staging/installer"
ditto "$app" "$staging/installer/Naro.app"
ln -s /Applications "$staging/installer/Applications"
hdiutil create -volname "Naro $version" -srcfolder "$staging/installer" \
    -fs HFS+ -format UDZO "$staging/Naro.dmg"
if [ -n "$signing_identity" ] && [ "$signing_identity" != - ]; then
    codesign --force --timestamp --sign "$signing_identity" "$staging/Naro.dmg"
fi
if [ -n "$notary_profile" ]; then
    xcrun notarytool submit "$staging/Naro.dmg" --keychain-profile "$notary_profile" --wait
    xcrun stapler staple "$staging/Naro.dmg"
    xcrun stapler validate "$staging/Naro.dmg"
fi
hdiutil verify "$staging/Naro.dmg"
mv -f "$staging/Naro.zip" "$archive"
mv -f "$staging/Naro.dmg" "$installer"
printf '%s\n' "$archive" "$installer"
