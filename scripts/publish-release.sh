#!/bin/bash
# Packages ~/Developer/exports/Daze.app (produced by scripts/export-release.sh) into a DMG,
# updates and signs the Sparkle appcast, uploads both to R2, tags the release, and updates the
# Homebrew cask. See docs/releasing.md for the full release process.
#
#   scripts/publish-release.sh
#
# Idempotent on retry: reuses an existing DMG in dist/ if it contains the identical signed app,
# and never overwrites an already-published DMG.
#
# scripts/release.conf (git-ignored) sets:
#   UPDATE_BUCKET       R2 bucket backing the update host
#   CLOUDFLARE_ACCOUNT  Cloudflare account ID owning the bucket
#   HOMEBREW_TAP        optional: git URL of a tap whose Casks/daze.rb to update. If the tap has
#                       no cask yet, scripts/homebrew-cask.rb (git-ignored) is copied in.
#
# Environment:
#   FIRST_RELEASE=1  initializes a new appcast when the feed does not yet exist
#   UPLOAD=0         stops after writing the DMG and signed appcast to dist/
#   SPARKLE_ACCOUNT  Keychain account for the Sparkle EdDSA key (default: daze)
#   SPARKLE_BIN      directory containing Sparkle's generate_appcast and generate_keys binaries
#   DMGBUILD         path to dmgbuild (default: ~/.venvs/tools/bin/dmgbuild)
set -euo pipefail

fail() { echo "publish-release: $*" >&2; exit 1; }

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="$repo/dist"
app="$HOME/Developer/exports/Daze.app"
upload="${UPLOAD:-1}"
sparkle_account="${SPARKLE_ACCOUNT:-daze}"
dmgbuild="${DMGBUILD:-$HOME/.venvs/tools/bin/dmgbuild}"

UPDATE_BUCKET="" CLOUDFLARE_ACCOUNT="" HOMEBREW_TAP=""
if [[ -f "$repo/scripts/release.conf" ]]; then source "$repo/scripts/release.conf"; fi

work="$(mktemp -d)"
mount="$work/mount"
mkdir "$mount"
trap 'hdiutil detach -quiet "$mount" 2>/dev/null || true; rm -rf "$work"' EXIT

cf() { CLOUDFLARE_ACCOUNT_ID="$CLOUDFLARE_ACCOUNT" command cf --quiet "$@"; }
info() { /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist" 2>/dev/null || true; }
# Returns the bundle's code signature CDHash.
cdhash() { codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^CDHash=//p' | head -n 1; }
status_of() { curl --silent --show-error --location --output "$2" --write-out '%{http_code}' "$1"; }

# Validate exported app

[[ -d "$app" ]] || fail "app not found at $app; run scripts/export-release.sh first"
version="$(info CFBundleShortVersionString)"
build="$(info CFBundleVersion)"
feed="$(info SUFeedURL)"
public_key="$(info SUPublicEDKey)"

project_version="$(xcrun xcodeproj setting get MARKETING_VERSION \
  --project "$repo/apple/Daze.xcodeproj" --target Daze --config Release |
  sed -n "s/^  Release: '\([^']*\)'.*/\1/p")"
[[ -n "$version" && "$version" == "$project_version" ]] ||
  fail "app version (${version:-unknown}) does not match project MARKETING_VERSION (${project_version:-unknown})"
[[ "$feed" == https://*/*/appcast.xml ]] ||
  fail "app is missing SUFeedURL; set DAZE_UPDATE_FEED in apple/Config/Local.xcconfig"
[[ -n "$public_key" ]] ||
  fail "app is missing SUPublicEDKey; set DAZE_UPDATE_KEY in apple/Config/Local.xcconfig"
xcrun stapler validate -q "$app" || fail "app failed stapler validation"
spctl --assess --type execute "$app" || fail "app failed Gatekeeper assessment"

base_url="${feed%/appcast.xml}"
# The update host maps each URL path directly to its R2 object key.
prefix="${base_url#https://*/}"
dmg_name="Daze-$version.dmg"
dmg="$dist/$dmg_name"
tag="v$version"

# Validate git state and Rust FFI build

git() { command git -C "$repo" "$@"; }
[[ -z "$(git status --porcelain)" ]] || fail "working tree has uncommitted changes"
git fetch --quiet origin
head="$(git rev-parse HEAD)"
[[ "$head" == "$(git rev-parse origin/main)" ]] || fail "HEAD does not match origin/main"
# Resolve tag target on origin; annotated tags expose the commit on the "^{}" ref.
tagged="$(git ls-remote --tags origin "$tag" "$tag^{}" | tail -n 1 | cut -f 1)"
[[ -z "$tagged" || "$tagged" == "$head" ]] || fail "tag $tag on origin points to a different commit"
tagged="$(git rev-parse --quiet --verify "$tag^{commit}" || true)"
[[ -z "$tagged" || "$tagged" == "$head" ]] || fail "local tag $tag points to a different commit"

# build-ffi.sh records profile and commit; Xcode links whichever static library is present.
read -r library_profile library_commit 2>/dev/null <"$repo/target/ffi-build" ||
  fail "missing target/ffi-build metadata; re-run scripts/export-release.sh"
[[ "$library_profile" == release ]] ||
  fail "Rust library is a $library_profile build (expected release); re-run scripts/export-release.sh"
git diff --quiet "$library_commit" "$head" -- crates Cargo.toml Cargo.lock .cargo \
  rust-toolchain.toml scripts/build-ffi.sh 2>/dev/null ||
  fail "Rust library is out of date with HEAD; re-run scripts/export-release.sh"

# Validate release tooling and credentials

if [[ -z "${SPARKLE_BIN:-}" ]]; then
  # Located in Xcode's resolved Sparkle package artifacts.
  SPARKLE_BIN="$(ls -td \
    "$HOME"/Library/Developer/Xcode/DerivedData/Daze-*/SourcePackages/artifacts/sparkle/Sparkle/bin \
    "$repo/apple/build/SourcePackages/artifacts/sparkle/Sparkle/bin" 2>/dev/null | head -n 1 || true)"
fi
[[ -x "$SPARKLE_BIN/generate_appcast" && -x "$SPARKLE_BIN/sign_update" ]] ||
  fail "Sparkle tools not found; resolve packages in Xcode or set SPARKLE_BIN"
[[ -x "$dmgbuild" ]] || fail "dmgbuild not found at $dmgbuild"
key="$("$SPARKLE_BIN/generate_keys" --account "$sparkle_account" -p)" ||
  fail "no Sparkle key in Keychain for account \"$sparkle_account\""
[[ "$key" == "$public_key" ]] ||
  fail "Keychain Sparkle public key does not match the app's SUPublicEDKey"

if [[ "$upload" == 1 ]]; then
  [[ -n "$UPDATE_BUCKET" && -n "$CLOUDFLARE_ACCOUNT" ]] ||
    fail "scripts/release.conf must set UPDATE_BUCKET and CLOUDFLARE_ACCOUNT"
  cf r2 buckets get "$UPDATE_BUCKET" >/dev/null ||
    fail "cannot access R2 bucket $UPDATE_BUCKET; sign in with: cf auth login"
fi

# Fetch and verify existing appcast

# Fetch the published appcast so release history does not depend on local state.
appcast="$work/appcast.xml"
status="$(status_of "$feed" "$appcast")" || fail "failed to fetch $feed"
case "$status" in
  200)
    # Verify the existing signature before modifying and re-signing the feed.
    "$SPARKLE_BIN/sign_update" --account "$sparkle_account" --verify "$appcast" >/dev/null ||
      fail "published appcast failed signature verification"
    # Remove any existing entry for this version left by a prior failed run.
    VERSION="$version" perl -0777 -i -pe '
      s{[ \t]*<item>.*?</item>\n?}{
        my $item = $&;
        $item =~ m{<sparkle:shortVersionString>\Q$ENV{VERSION}\E<} ? "" : $item
      }gse' "$appcast"
    newest="$(sed -n 's/.*<sparkle:version>\([^<]*\)<.*/\1/p' "$appcast" | sort -V | tail -n 1)"
    [[ -z "$newest" || "$build" != "$newest" &&
      "$(printf '%s\n' "$newest" "$build" | sort -V | tail -n 1)" == "$build" ]] ||
      fail "build $build is not greater than published build $newest; increment CURRENT_PROJECT_VERSION"
    ;;
  404)
    [[ "${FIRST_RELEASE:-0}" == 1 ]] ||
      fail "$feed returned 404; set FIRST_RELEASE=1 to initialize the appcast"
    rm -f "$appcast"
    ;;
  *) fail "$feed returned HTTP $status" ;;
esac

# Build or reuse DMG

holds_app() {
  diskutil image attach --readOnly --nobrowse --mountPoint "$mount" "$dmg" >/dev/null || return 1
  local result=0
  [[ "$(cdhash "$mount/Daze.app")" == "$(cdhash "$app")" ]] &&
    spctl --assess --type execute "$mount/Daze.app" || result=1
  hdiutil detach -quiet "$mount"
  return "$result"
}

mkdir -p "$dist"
if [[ -f "$dmg" ]] && holds_app; then
  echo "publish-release: reusing existing dist/$dmg_name"
else
  rm -f "$dmg"
  "$dmgbuild" -s "$repo/scripts/dmg/settings.py" -D app="$app" \
    -D background="$repo/scripts/dmg/background.png" Daze "$dmg" >/dev/null
  holds_app || { rm -f "$dmg"; fail "app inside generated DMG failed verification against exported bundle"; }
  echo "publish-release: created dist/$dmg_name"
fi

# Generate and sign appcast

archives="$work/archives"
mkdir "$archives"
cp "$dmg" "$archives/"
# generate_appcast reads release notes from a markdown file matching the DMG basename.
"$repo/scripts/changelog.sh" "$version" >"$archives/Daze-$version.md" ||
  fail "missing release notes for $version in CHANGELOG.md"
"$SPARKLE_BIN/generate_appcast" --account "$sparkle_account" --embed-release-notes \
  --download-url-prefix "$base_url/" -o "$appcast" "$archives"
grep -qF "url=\"$base_url/$dmg_name\"" "$appcast" || fail "generated appcast is missing enclosure for $dmg_name"
cp "$appcast" "$dist/appcast.xml"

if [[ "$upload" != 1 ]]; then
  echo "publish-release: wrote dist/$dmg_name and dist/appcast.xml (UPLOAD=0, skipped upload)"
  exit 0
fi

# Upload artifacts and push git tag

# put <file> <name> <content type>
put() {
  echo "publish-release: uploading $2"
  cf r2 objects put "$prefix/$2" --bucket-name "$UPDATE_BUCKET" --file "$1" --content-type "$3" \
    >/dev/null || fail "failed to upload $2"
  serves "$2" "$1" || fail "readback verification failed for $base_url/$2"
}
serves() { curl --fail --silent --show-error --location "$base_url/$1" | cmp -s - "$2"; }

# Upload the DMG before the appcast so the feed never references a missing artifact.
status="$(status_of "$base_url/$dmg_name" "$work/published.dmg")" || fail "failed to query $base_url/$dmg_name"
case "$status" in
  200)
    cmp -s "$work/published.dmg" "$dmg" ||
      fail "a different $dmg_name is already published; increment the version instead of overwriting"
    ;;
  404) put "$dmg" "$dmg_name" application/octet-stream ;;
  *) fail "$base_url/$dmg_name returned HTTP $status" ;;
esac
put "$appcast" appcast.xml application/xml

git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null ||
  git tag --annotate --message "Daze $version" "$tag" "$head"
git push --quiet origin "refs/tags/$tag"

# Update Homebrew cask

if [[ -n "$HOMEBREW_TAP" ]]; then
  tap="$work/tap"
  command git clone --quiet --depth 1 "$HOMEBREW_TAP" "$tap"
  cask="$tap/Casks/daze.rb"
  if [[ ! -f "$cask" && -f "$repo/scripts/homebrew-cask.rb" ]]; then
    cp "$repo/scripts/homebrew-cask.rb" "$cask"
  fi
  if [[ -f "$cask" ]]; then
    sha256="$(shasum -a 256 "$dmg" | cut -d ' ' -f 1)"
    sed -i '' -E -e "s/^(  version )\"[^\"]*\"/\1\"$version\"/" \
      -e "s/^(  sha256 )\"[^\"]*\"/\1\"$sha256\"/" "$cask"
    grep -qF "\"$sha256\"" "$cask" || fail "failed to update sha256 in Casks/daze.rb"
    command git -C "$tap" add Casks/daze.rb
    if ! command git -C "$tap" diff --cached --quiet; then
      command git -C "$tap" commit --quiet --message "Daze $version"
      command git -C "$tap" push --quiet origin HEAD
    fi
    echo "publish-release: updated Homebrew cask to $version"
  else
    echo "publish-release: skipped Homebrew tap (Casks/daze.rb not found)"
  fi
fi

echo "publish-release: published Daze $version ($build)"
echo "  $feed"
echo "  $base_url/$dmg_name"
