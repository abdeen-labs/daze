#!/bin/bash
# Builds the Mac app for release and exports it, notarized by Apple, to ~/Developer/exports/Daze.app,
# where scripts/publish-release.sh picks it up. Does what Archive and Distribute App > Direct
# Distribution do in Xcode, and leaves the archive in the Organizer. docs/releasing.md describes the
# whole release.
#
#   scripts/export-release.sh
#
# Needs a Developer ID Application certificate, and the Apple account signed in to Xcode. Uploads the
# app to Apple's notary service, but publishes nothing.
set -euo pipefail

fail() { echo "export-release: $*" >&2; exit 1; }

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exports="$HOME/Developer/exports"
archive="$HOME/Library/Developer/Xcode/Archives/$(date +%F)/Daze $(date +%H.%M.%S).xcarchive"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Runs xcodebuild quietly, and shows its errors if it fails.
xcode() {
  xcodebuild "$@" >"$work/log" 2>&1 && return
  grep -E "error:|\*\* .* FAILED" "$work/log" | sort -u >&2 || tail -n 20 "$work/log" >&2
  return 1
}

[[ -z "$(git -C "$repo" status --porcelain)" ]] ||
  echo "export-release: warning: uncommitted changes will be in the app; commit before publishing" >&2

"$repo/scripts/build-ffi.sh" >"$work/ffi" 2>&1 || { tail -n 20 "$work/ffi" >&2; fail "couldn't build the Rust library"; }

echo "export-release: archiving"
xcode archive -project "$repo/apple/Daze.xcodeproj" -scheme Daze -configuration Release \
  -destination 'generic/platform=macOS' -archivePath "$archive" -allowProvisioningUpdates ||
  fail "couldn't archive the app"

echo "export-release: uploading to Apple's notary service"
plutil -create xml1 "$work/options.plist"
plutil -insert method -string developer-id "$work/options.plist"
plutil -insert destination -string upload "$work/options.plist"
xcode -exportArchive -archivePath "$archive" -exportOptionsPlist "$work/options.plist" \
  -allowProvisioningUpdates || fail "couldn't upload the app"

echo "export-release: waiting for Apple"
for attempt in {1..60}; do
  if xcodebuild -exportNotarizedApp -archivePath "$archive" -exportPath "$work/app" \
    >"$work/log" 2>&1; then break; fi
  # A rejection is final. Anything else means that Apple is still working on it.
  if grep -qiE "notarization failed|was not notarized|rejected|invalid" "$work/log"; then
    grep "error:" "$work/log" >&2 || true
    fail "Apple did not notarize the app; the Organizer has the details"
  fi
  if ((attempt == 60)); then
    tail -n 5 "$work/log" >&2
    fail "Apple hasn't answered. Export the app from the Organizer later."
  fi
  sleep 15
done

app="$work/app/Daze.app"
xcrun stapler validate -q "$app" || fail "the exported app is not notarized and stapled"
spctl --assess --type execute "$app" || fail "Gatekeeper rejects the exported app"
mkdir -p "$exports"
rm -rf "$exports/Daze.app"
ditto "$app" "$exports/Daze.app"

version() { /usr/libexec/PlistBuddy -c "Print :$1" "$exports/Daze.app/Contents/Info.plist"; }
echo "export-release: exported Daze $(version CFBundleShortVersionString) ($(version CFBundleVersion)) to $exports"
