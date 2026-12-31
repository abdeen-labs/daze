#!/bin/bash
# Publishes the Mac app that scripts/export-release.sh put in ~/Developer/exports/Daze.app: makes a
# DMG, adds it to the signed appcast, uploads both, tags the release, and updates the Homebrew cask.
# docs/releasing.md describes the whole release.
#
#   scripts/publish-release.sh
#
# Safe to run again after a failure. It reuses the DMG in dist/ if it holds the same app, and never
# replaces a published DMG.
#
# scripts/release.conf (git-ignored) sets:
#   UPDATE_BUCKET       R2 bucket behind the update host
#   CLOUDFLARE_ACCOUNT  ID of the Cloudflare account that has the bucket
#   HOMEBREW_TAP        optional: git URL of a tap whose Casks/daze.rb to update. If the tap has no
#                       cask yet, scripts/homebrew-cask.rb (git-ignored) is added as the first one.
#
# Environment:
#   FIRST_RELEASE=1  starts a new appcast; needed only when the feed doesn't exist yet
#   UPLOAD=0         stops after writing the DMG and the signed appcast to dist/
#   SPARKLE_ACCOUNT  Keychain account of the Sparkle key (default: daze)
#   SPARKLE_BIN      folder with Sparkle's generate_appcast and generate_keys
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
# Hash of an app's signature, which covers everything in the bundle.
cdhash() { codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^CDHash=//p' | head -n 1; }
status_of() { curl --silent --show-error --location --output "$2" --write-out '%{http_code}' "$1"; }

# The app

[[ -d "$app" ]] || fail "no app at $app. Run scripts/export-release.sh."
version="$(info CFBundleShortVersionString)"
build="$(info CFBundleVersion)"
feed="$(info SUFeedURL)"
public_key="$(info SUPublicEDKey)"

project_version="$(xcrun xcodeproj setting get MARKETING_VERSION \
  --project "$repo/apple/Daze.xcodeproj" --target Daze --config Release |
  sed -n "s/^  Release: '\([^']*\)'.*/\1/p")"
[[ -n "$version" && "$version" == "$project_version" ]] ||
  fail "the app is version ${version:-unknown}, but the project is ${project_version:-unknown}"
[[ "$feed" == https://*/*/appcast.xml ]] ||
  fail "the app has no feed address. Set DAZE_UPDATE_FEED in apple/Config/Local.xcconfig."
[[ -n "$public_key" ]] ||
  fail "the app has no public key. Set DAZE_UPDATE_KEY in apple/Config/Local.xcconfig."
xcrun stapler validate -q "$app" || fail "the app is not notarized and stapled"
spctl --assess --type execute "$app" || fail "Gatekeeper rejects the app"

base_url="${feed%/appcast.xml}"
# The update host serves each object of the bucket at the path that matches its key.
prefix="${base_url#https://*/}"
dmg_name="Daze-$version.dmg"
dmg="$dist/$dmg_name"
tag="v$version"

# The commit

git() { command git -C "$repo" "$@"; }
[[ -z "$(git status --porcelain)" ]] || fail "the checkout has uncommitted changes"
git fetch --quiet origin
head="$(git rev-parse HEAD)"
[[ "$head" == "$(git rev-parse origin/main)" ]] || fail "HEAD is not origin/main"
# The commit that a tag names on origin; an annotated tag lists its commit on a "^{}" line.
tagged="$(git ls-remote --tags origin "$tag" "$tag^{}" | tail -n 1 | cut -f 1)"
[[ -z "$tagged" || "$tagged" == "$head" ]] || fail "$tag on origin names another commit"
tagged="$(git rev-parse --quiet --verify "$tag^{commit}" || true)"
[[ -z "$tagged" || "$tagged" == "$head" ]] || fail "$tag names another commit"

# build-ffi.sh records what it built. Xcode links whatever is there, even a debug build.
read -r library_profile library_commit 2>/dev/null <"$repo/target/ffi-build" ||
  fail "no record of the Rust library. Run scripts/export-release.sh again."
[[ "$library_profile" == release ]] ||
  fail "the Rust library is a $library_profile build. Run scripts/export-release.sh again."
git diff --quiet "$library_commit" "$head" -- crates Cargo.toml Cargo.lock .cargo \
  rust-toolchain.toml scripts/build-ffi.sh 2>/dev/null ||
  fail "the Rust library is older than the code. Run scripts/export-release.sh again."

# The tools

if [[ -z "${SPARKLE_BIN:-}" ]]; then
  # Xcode downloads them with the Sparkle package.
  SPARKLE_BIN="$(ls -td \
    "$HOME"/Library/Developer/Xcode/DerivedData/Daze-*/SourcePackages/artifacts/sparkle/Sparkle/bin \
    "$repo/apple/build/SourcePackages/artifacts/sparkle/Sparkle/bin" 2>/dev/null | head -n 1 || true)"
fi
[[ -x "$SPARKLE_BIN/generate_appcast" && -x "$SPARKLE_BIN/sign_update" ]] ||
  fail "Sparkle's tools are missing. Open the project in Xcode to download them."
[[ -x "$dmgbuild" ]] || fail "no dmgbuild at $dmgbuild"
key="$("$SPARKLE_BIN/generate_keys" --account "$sparkle_account" -p)" ||
  fail "the Keychain has no Sparkle key for the account \"$sparkle_account\""
[[ "$key" == "$public_key" ]] ||
  fail "the Sparkle key in the Keychain is not the app's. Installed copies accept only the app's."

if [[ "$upload" == 1 ]]; then
  [[ -n "$UPDATE_BUCKET" && -n "$CLOUDFLARE_ACCOUNT" ]] ||
    fail "scripts/release.conf must set UPDATE_BUCKET and CLOUDFLARE_ACCOUNT"
  cf r2 buckets get "$UPDATE_BUCKET" >/dev/null ||
    fail "cf can't reach the bucket $UPDATE_BUCKET. Sign in with: cf auth login"
fi

# The current feed

# Start from the published appcast, so its history doesn't depend on this checkout.
appcast="$work/appcast.xml"
status="$(status_of "$feed" "$appcast")" || fail "can't reach $feed"
case "$status" in
  200)
    # This script signs what it downloads here, so the feed must carry the key's signature already.
    "$SPARKLE_BIN/sign_update" --account "$sparkle_account" --verify "$appcast" >/dev/null ||
      fail "the published feed has no valid signature. Someone else may have changed it."
    # Drop an entry for this same version, which a failed run may have left.
    VERSION="$version" perl -0777 -i -pe '
      s{[ \t]*<item>.*?</item>\n?}{
        my $item = $&;
        $item =~ m{<sparkle:shortVersionString>\Q$ENV{VERSION}\E<} ? "" : $item
      }gse' "$appcast"
    newest="$(sed -n 's/.*<sparkle:version>\([^<]*\)<.*/\1/p' "$appcast" | sort -V | tail -n 1)"
    [[ -z "$newest" || "$build" != "$newest" &&
      "$(printf '%s\n' "$newest" "$build" | sort -V | tail -n 1)" == "$build" ]] ||
      fail "build $build is not higher than the published $newest. Raise CURRENT_PROJECT_VERSION."
    ;;
  404)
    [[ "${FIRST_RELEASE:-0}" == 1 ]] ||
      fail "$feed doesn't exist. For the first release, run with FIRST_RELEASE=1."
    rm -f "$appcast"
    ;;
  *) fail "$feed answered $status" ;;
esac

# The DMG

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
  echo "publish-release: dist/$dmg_name already holds this app"
else
  rm -f "$dmg"
  "$dmgbuild" -s "$repo/scripts/dmg/settings.py" -D app="$app" \
    -D background="$repo/scripts/dmg/background.png" Daze "$dmg" >/dev/null
  holds_app || { rm -f "$dmg"; fail "the app in the new DMG is not the exported app"; }
  echo "publish-release: made dist/$dmg_name"
fi

# The appcast

archives="$work/archives"
mkdir "$archives"
cp "$dmg" "$archives/"
# generate_appcast takes release notes from a file with the DMG's name.
"$repo/scripts/changelog.sh" "$version" >"$archives/Daze-$version.md" ||
  fail "write the release notes in CHANGELOG.md first"
"$SPARKLE_BIN/generate_appcast" --account "$sparkle_account" --embed-release-notes \
  --download-url-prefix "$base_url/" -o "$appcast" "$archives"
grep -qF "url=\"$base_url/$dmg_name\"" "$appcast" || fail "the new appcast has no entry for $dmg_name"
cp "$appcast" "$dist/appcast.xml"

if [[ "$upload" != 1 ]]; then
  echo "publish-release: wrote dist/$dmg_name and dist/appcast.xml; nothing was uploaded"
  exit 0
fi

# Upload

# put <file> <name> <content type>
put() {
  echo "publish-release: uploading $2"
  cf r2 objects put "$prefix/$2" --bucket-name "$UPDATE_BUCKET" --file "$1" --content-type "$3" \
    >/dev/null || fail "couldn't upload $2"
  serves "$2" "$1" || fail "$base_url/$2 is not the file that was uploaded"
}
serves() { curl --fail --silent --show-error --location "$base_url/$1" | cmp -s - "$2"; }

# The DMG goes first, so the appcast never points at a missing file.
status="$(status_of "$base_url/$dmg_name" "$work/published.dmg")" || fail "can't reach $base_url"
case "$status" in
  200)
    cmp -s "$work/published.dmg" "$dmg" ||
      fail "a different $dmg_name is already published. Raise the version instead of replacing it."
    ;;
  404) put "$dmg" "$dmg_name" application/octet-stream ;;
  *) fail "$base_url/$dmg_name answered $status" ;;
esac
put "$appcast" appcast.xml application/xml

git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null ||
  git tag --annotate --message "Daze $version" "$tag" "$head"
git push --quiet origin "refs/tags/$tag"

# Homebrew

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
    grep -qF "\"$sha256\"" "$cask" || fail "couldn't update Casks/daze.rb"
    command git -C "$tap" add Casks/daze.rb
    if ! command git -C "$tap" diff --cached --quiet; then
      command git -C "$tap" commit --quiet --message "Daze $version"
      command git -C "$tap" push --quiet origin HEAD
    fi
    echo "publish-release: the Homebrew cask is at $version"
  else
    echo "publish-release: the Homebrew tap has no Casks/daze.rb, so it was skipped"
  fi
fi

echo "publish-release: published Daze $version ($build)"
echo "  $feed"
echo "  $base_url/$dmg_name"
