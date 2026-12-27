#!/bin/sh
# Packs build/suitefiles.app into build/suitefiles-mac.dmg: the app and a link to
# /Applications to drag it onto. Run ./build.sh first. The name has no version in it, so
# README can link releases/latest/download/suitefiles-mac.dmg. (The app in it runs on Apple
# silicon and Intel; a copy named suitefiles-mac-arm64.dmg, as it was called when it was
# Apple silicon only, keeps the links made then working.)
#
# Signing and notarization happen by themselves when this Mac is set up for them:
#   - a "Developer ID Application" certificate in the keychain (Xcode › Settings › Accounts
#     › Manage Certificates), or SIGN_ID set to the identity to use;
#   - a notarytool profile named "suitefiles" (or NOTARY_PROFILE), made once with
#     xcrun notarytool store-credentials suitefiles --apple-id … --team-id …
# Without the certificate the app keeps build.sh's ad-hoc signature and macOS asks the
# person who downloads it to allow it once (Privacy & Security › Open Anyway).
set -eu
cd "$(dirname "$0")/.."
# (APP: another bundle to pack, such as the one vpk made in release.sh)
APP="${APP:-build/suitefiles.app}"
OUT=build/suitefiles-mac.dmg
PROFILE="${NOTARY_PROFILE:-suitefiles}"
[ -d "$APP" ] || { echo "no $APP: run ./build.sh first" >&2; exit 1; }

# (by its SHA-1: a name with letters such as "Ö" does not survive the trip through the shell)
ID="${SIGN_ID:-$(security find-identity -v -p codesigning | awk '/"Developer ID Application: / { print $2; exit }')}"

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/suitefiles.app"

if [ -n "$ID" ] && codesign -dv --verbose=2 "$STAGE/suitefiles.app" 2>&1 | grep -q "Authority=Developer ID Application"; then
    echo "the app is already signed with a Developer ID (by vpk): kept as it is"
elif [ -n "$ID" ]; then
    # the hardened runtime and a secure timestamp are what notarization asks for; the app
    # needs no entitlements (it only receives Apple Events, and Ferry's local network use is
    # declared in Info.plist)
    echo "signing with $ID"
    codesign --force --options runtime --timestamp --sign "$ID" "$STAGE/suitefiles.app"
    codesign --verify --strict --deep "$STAGE/suitefiles.app"
else
    echo "no Developer ID certificate: the app stays ad-hoc signed and is not notarized" >&2
fi

ln -s /Applications "$STAGE/Applications"
rm -f "$OUT"
hdiutil create -volname suitefiles -srcfolder "$STAGE" -fs APFS -format ULFO -quiet "$OUT"

if [ -n "$ID" ]; then
    codesign --force --timestamp --sign "$ID" "$OUT"
    if xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null 2>&1; then
        echo "notarizing (usually a few minutes)…"
        xcrun notarytool submit "$OUT" --keychain-profile "$PROFILE" --wait
        # the ticket goes into the image, so it opens without a network check too
        xcrun stapler staple "$OUT"
        xcrun stapler validate "$OUT"
        spctl --assess --type open --context context:primary-signature -v "$OUT"
    else
        echo "no notarytool profile \"$PROFILE\": signed but not notarized" >&2
    fi
fi

echo "$OUT ($(du -h "$OUT" | cut -f1 | tr -d ' '), version $(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist"))"
