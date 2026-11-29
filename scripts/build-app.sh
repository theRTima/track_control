#!/bin/bash
# Builds TrackControl.app for one or both architectures into build/<arch>/.
#
#   ./scripts/build-app.sh                 # arm64 and x86_64
#   TRACKCONTROL_ARCHS=arm64 ./scripts/build-app.sh
#
# The build lives here, not in the workflow: Actions runs make-dmg.sh, which runs
# this, and passes TRACKCONTROL_ARCHS and TRACKCONTROL_SIGN_IDENTITY ("-" for
# ad-hoc on a machine without the local certificate).
set -euo pipefail
cd "$(dirname "$0")/.."

ARCHS="${TRACKCONTROL_ARCHS:-arm64 x86_64}"
BUILD_DIR="${TRACKCONTROL_BUILD_DIR:-build}"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BUNDLE_ID="com.rtima.trackcontrol"

triple_for() {
    case "$1" in
        arm64) echo aarch64-apple-darwin ;;
        x86_64) echo x86_64-apple-darwin ;;
        *) echo "unknown architecture: $1" >&2; exit 2 ;;
    esac
}

# Signing with a stable local identity keeps the Accessibility permission across
# rebuilds; ad-hoc signing gives every build a new identity and macOS forgets the
# grant. Set TRACKCONTROL_SIGN_IDENTITY to pick one explicitly.
IDENTITY="${TRACKCONTROL_SIGN_IDENTITY:-}"
if [ -z "$IDENTITY" ]; then
    IDENTITY=$(security find-identity -v -p codesigning 2>/dev/null \
        | grep "TrackControl Local Signing" | grep -v "Invalid" | head -1 | awk '{print $2}' || true)
fi

for arch in $ARCHS; do
    triple=$(triple_for "$arch")
    rustup target add "$triple" >/dev/null 2>&1 || true
    cargo build --release --target "$triple"

    APP="$BUILD_DIR/$arch/TrackControl.app"
    rm -rf "$APP"
    mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
    cp -f "target/$triple/release/trackcontrol" "$APP/Contents/MacOS/TrackControl"
    # Drop local symbols: smaller, and the signature below covers the result.
    strip -x "$APP/Contents/MacOS/TrackControl"
    cp -f Resources/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
    # The menu bar glyph: the app icon's silhouette, as a template image.
    cp -f Resources/MenuBarIcon.png "$APP/Contents/Resources/MenuBarIcon.png"
    cp -f Resources/MenuBarIcon@2x.png "$APP/Contents/Resources/MenuBarIcon@2x.png"

    cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>Track Control</string>
	<key>CFBundleDisplayName</key>
	<string>Track Control</string>
	<key>CFBundleExecutable</key>
	<string>TrackControl</string>
	<key>CFBundleIdentifier</key>
	<string>${BUNDLE_ID}</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>${VERSION}</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>LSMinimumSystemVersion</key>
	<string>14.0</string>
	<key>LSUIElement</key>
	<true/>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
PLIST

    if [ -n "$IDENTITY" ]; then
        codesign --force --sign "$IDENTITY" "$APP"
        echo "$arch: signed with $IDENTITY"
    else
        codesign --force --sign - "$APP"
        echo "$arch: signed ad-hoc (Accessibility has to be granted again after each build)"
    fi
    echo "$arch: $APP ($(lipo -archs "$APP/Contents/MacOS/TrackControl"))"
done

echo "version $VERSION"
