#!/bin/bash
# Builds one disk image per architecture:
#   build/TrackControl-<version>-arm64.dmg   (Apple silicon)
#   build/TrackControl-<version>-x86_64.dmg  (Intel)
#
# The apps inside are ad-hoc signed on purpose: the local development certificate
# is only trusted on this machine, so a bundle signed with it would fail
# verification everywhere else.
#
# This script and build-app.sh are the whole build: GitHub Actions calls them and
# adds nothing of its own (.github/workflows/build.yml), so what runs there is what
# runs here. It takes TRACKCONTROL_ARCHS to build the one architecture a runner has.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# One image per architecture by default; CI builds each on its own runner and
# passes the one it has.
for ARCH in ${TRACKCONTROL_ARCHS:-arm64 x86_64}; do
    APP="build/release/$ARCH/TrackControl.app"
    DMG="build/TrackControl-$VERSION-$ARCH.dmg"
    STAGE="build/stage-$ARCH"
    MOUNT="build/mount-$ARCH"

    # The bundle for this image is ad-hoc signed; the development build in
    # build/<arch>/ keeps its stable signature and its Accessibility grant, so
    # these builds go to their own folder rather than over it.
    TRACKCONTROL_BUILD_DIR=build/release TRACKCONTROL_ARCHS="$ARCH" \
        TRACKCONTROL_SIGN_IDENTITY=- ./scripts/build-app.sh

    rm -rf "$STAGE" "$MOUNT"
    mkdir -p "$STAGE" "$MOUNT"
    cp -R "$APP" "$STAGE/"
    ln -s /Applications "$STAGE/Applications"
    hdiutil create -quiet -volname "Track Control" -srcfolder "$STAGE" -ov -format UDZO "$DMG"

    # Prove the image mounts and the copy inside has the expected slice, the
    # version and a signature that verifies.
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MOUNT" "$DMG"
    BUILT=$(lipo -archs "$MOUNT/TrackControl.app/Contents/MacOS/TrackControl")
    if [ "$BUILT" != "$ARCH" ]; then
        echo "$DMG holds $BUILT, expected $ARCH" >&2
        hdiutil detach -quiet "$MOUNT"
        exit 1
    fi
    INSIDE=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" \
        "$MOUNT/TrackControl.app/Contents/Info.plist")
    if [ "$INSIDE" != "$VERSION" ]; then
        echo "$DMG holds version $INSIDE, expected $VERSION" >&2
        hdiutil detach -quiet "$MOUNT"
        exit 1
    fi
    if ! codesign -v "$MOUNT/TrackControl.app" 2>/dev/null; then
        echo "Signature check failed inside $DMG" >&2
        hdiutil detach -quiet "$MOUNT"
        exit 1
    fi
    hdiutil detach -quiet "$MOUNT"
    rm -rf "$STAGE" "$MOUNT"

    echo "Built $DMG ($(du -h "$DMG" | cut -f1), $ARCH, version $VERSION)"
done
