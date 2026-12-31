#!/bin/bash
# Builds daze-ffi as a static library, generates its Swift bindings, and assembles the
# XCFramework that the local Swift package in apple/DazeFFI wraps. Also builds the daze-mcp
# helper that the Mac app embeds.
#
#   scripts/build-ffi.sh              Mac, iPhone and iOS Simulator, release
#   scripts/build-ffi.sh --mac        Mac only, debug. Quick, but iOS builds then fail
#                                     to link until the full build runs again.
#   scripts/build-ffi.sh --debug      debug profile (combines with either form)
#   scripts/build-ffi.sh --release    release profile (combines with either form)
set -euo pipefail

usage() { sed -n '2,11s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"; }
fail() { echo "build-ffi: $*" >&2; exit 1; }

mac_only=false
profile=""
for arg in "$@"; do
  case "$arg" in
    --mac) mac_only=true ;;
    --debug) profile=debug ;;
    --release) profile=release ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; fail "unknown argument: $arg" ;;
  esac
done

if $mac_only; then
  targets=(aarch64-apple-darwin)
  profile="${profile:-debug}"
else
  targets=(aarch64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim)
  profile="${profile:-release}"
fi

# Cargo reads .cargo/config.toml and rust-toolchain.toml from the working directory.
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"

# rustup's directory is often missing from PATH in non-login shells.
command -v cargo >/dev/null || export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || fail "cargo not found; install Rust with rustup"

target_dir="$repo/target"
export CARGO_TARGET_DIR="$target_dir"
package="$repo/apple/DazeFFI"
generated="$package/Sources/DazeFFI/Generated"
xcframework="$package/daze_ffiFFI.xcframework"
helpers="$package/Helpers"

# Everything is assembled here, and replaces the previous outputs only on success.
staging="$target_dir/ffi-staging"
rm -rf "$staging"
# The subdirectory must be named after the C module: Xcode copies the header folders of
# every static library into one place, and a bare module.modulemap there collides.
headers="$staging/include/daze_ffiFFI"
mkdir -p "$headers" "$staging/swift"

cargo_flags=(--locked -p daze-ffi --lib)
if [[ "$profile" == release ]]; then cargo_flags+=(--release); fi
target_flags=()
for target in "${targets[@]}"; do target_flags+=(--target "$target"); done
echo "build-ffi: building ${targets[*]} ($profile)"
cargo build "${cargo_flags[@]}" "${target_flags[@]}"

library() { echo "$target_dir/$1/$profile/libdaze_ffi.a"; }
bindgen() {
  cargo run --locked --quiet -p uniffi-bindgen --bin uniffi-bindgen-swift -- "$@"
}

echo "build-ffi: generating Swift bindings"
metadata_library="$(library "${targets[0]}")"
bindgen "$metadata_library" "$staging/swift" --swift-sources
bindgen "$metadata_library" "$headers" --headers
bindgen "$metadata_library" "$headers" --modulemap \
  --module-name daze_ffiFFI --modulemap-filename module.modulemap

# Xcode signs the helper again when it copies it into the app. It keeps what is set here: the
# identifier, the sandbox, and the hardened runtime.
echo "build-ffi: building the daze-mcp helper"
helper_flags=(--locked -p daze-mcp --bin daze-mcp --target aarch64-apple-darwin)
if [[ "$profile" == release ]]; then helper_flags+=(--release); fi
cargo build "${helper_flags[@]}"
mkdir -p "$staging/helpers"
cp "$target_dir/aarch64-apple-darwin/$profile/daze-mcp" "$staging/helpers/"
if [[ "$profile" == release ]]; then strip -S "$staging/helpers/daze-mcp"; fi
codesign --force --sign - --identifier dev.abdeen.calendar.mcp --options runtime \
  --entitlements "$repo/apple/Config/DazeMCP.entitlements" "$staging/helpers/daze-mcp"

# bindgen can succeed without writing anything when it finds no metadata.
for file in "$staging/swift/daze_ffi.swift" "$headers/daze_ffiFFI.h" "$headers/module.modulemap"; do
  [[ -s "$file" ]] || fail "bindgen did not write $file"
done

xcframework_flags=()
for target in "${targets[@]}"; do
  xcframework_flags+=(-library "$(library "$target")" -headers "$staging/include")
done
xcodebuild -create-xcframework "${xcframework_flags[@]}" \
  -output "$staging/daze_ffiFFI.xcframework"

rm -rf "$generated" "$xcframework" "$helpers"
# A fresh checkout has no Sources/DazeFFI yet: everything in it is generated.
mkdir -p "$(dirname "$generated")"
mv "$staging/swift" "$generated"
mv "$staging/daze_ffiFFI.xcframework" "$xcframework"
mv "$staging/helpers" "$helpers"
rm -rf "$staging"
# scripts/publish-release.sh reads this to refuse a debug or outdated library.
commit="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
[[ -z "$(git status --porcelain -- crates Cargo.toml Cargo.lock 2>/dev/null)" ]] || commit=uncommitted
echo "$profile $commit" >"$target_dir/ffi-build"
echo "build-ffi: wrote $xcframework and $helpers/daze-mcp"
