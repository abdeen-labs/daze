#!/bin/bash
# Builds the macOS Release app, submits it for Apple notarization, and exports the stapled bundle
# to ~/Developer/exports/Daze.app for scripts/publish-release.sh. Equivalent to Xcode's Archive
# followed by Distribute App > Direct Distribution; retains the archive in Xcode Organizer.
# See docs/releasing.md for the full release process.
#
#   scripts/export-release.sh
#
# Requires a Developer ID Application certificate and an Apple account signed in to Xcode.
# Uploads the archive to Apple's notary service but does not publish a release.
set -euo pipefail

fail() { echo "export-release: $*" >&2; exit 1; }

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exports="$HOME/Developer/exports"
archive="$HOME/Library/Developer/Xcode/Archives/$(date +%F)/Daze $(date +%H.%M.%S).xcarchive"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Runs xcodebuild quietly and prints error lines on failure.
xcode() {
  xcodebuild "$@" >"$work/log" 2>&1 && return
  grep -E "error:|\*\* .* FAILED" "$work/log" | sort -u >&2 || tail -n 20 "$work/log" >&2
  return 1
}

[[ -z "$(git -C "$repo" status --porcelain)" ]] ||
  echo "export-release: warning: uncommitted changes will be included in the build; commit before publishing" >&2

"$repo/scripts/build-ffi.sh" >"$work/ffi" 2>&1 || { tail -n 20 "$work/ffi" >&2; fail "failed to build Rust library"; }

echo "export-release: archiving"
xcode archive -project "$repo/apple/Daze.xcodeproj" -scheme Daze -configuration Release \
  -destination 'generic/platform=macOS' -archivePath "$archive" -allowProvisioningUpdates ||
  fail "failed to archive app"

echo "export-release: uploading archive for notarization"
plutil -create xml1 "$work/options.plist"
plutil -insert method -string developer-id "$work/options.plist"
plutil -insert destination -string upload "$work/options.plist"
xcode -exportArchive -archivePath "$archive" -exportOptionsPlist "$work/options.plist" \
  -allowProvisioningUpdates || fail "failed to upload archive for notarization"

echo "export-release: waiting for notarization"
for attempt in {1..60}; do
  if xcodebuild -exportNotarizedApp -archivePath "$archive" -exportPath "$work/app" \
    >"$work/log" 2>&1; then break; fi
  # Stop immediately on rejection; otherwise retry while notarization is in progress.
  if grep -qiE "notarization failed|was not notarized|rejected|invalid" "$work/log"; then
    grep "error:" "$work/log" >&2 || true
    fail "notarization rejected; inspect details in Xcode Organizer"
  fi
  if ((attempt == 60)); then
    tail -n 5 "$work/log" >&2
    fail "notarization timed out; export the app from Xcode Organizer later"
  fi
  sleep 15
done

app="$work/app/Daze.app"
xcrun stapler validate -q "$app" || fail "exported app failed stapler validation"
spctl --assess --type execute "$app" || fail "exported app failed Gatekeeper assessment"
mkdir -p "$exports"
rm -rf "$exports/Daze.app"
ditto "$app" "$exports/Daze.app"

version() { /usr/libexec/PlistBuddy -c "Print :$1" "$exports/Daze.app/Contents/Info.plist"; }
echo "export-release: exported Daze $(version CFBundleShortVersionString) ($(version CFBundleVersion)) to $exports"
