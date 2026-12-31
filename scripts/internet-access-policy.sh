#!/bin/sh
# Embeds the Little Snitch Internet Access Policy in the macOS app bundle. Run by the Daze
# target's "Add Internet Access Policy" build phase.
#
# Xcode expands build settings only in Info.plist, so this script substitutes the hosts of the
# alert server (DAZE_SYNC_HOST) and the update feed (DAZE_UPDATE_FEED) into the policy, and omits
# the entry of a setting that is empty.
set -eu

[ "$PLATFORM_NAME" = macosx ] || exit 0

policy="$SCRIPT_OUTPUT_FILE_0"

mkdir -p "$(dirname "$policy")"
cp "$SCRIPT_INPUT_FILE_0" "$policy"

# substitute <setting> <host, with an optional port>
substitute() {
    index=0
    while entry=$(plutil -extract "Connections.$index.Host" raw "$policy" 2>/dev/null); do
        if [ "$entry" != "\$($1)" ]; then
            index=$((index + 1))
            continue
        fi
        if [ -z "$2" ]; then
            plutil -remove "Connections.$index" "$policy"
        else
            # Little Snitch does not match a host with a port suffix or uppercase letters.
            name=$(printf %s "${2%:*}" | tr '[:upper:]' '[:lower:]')
            plutil -replace "Connections.$index.Host" -string "$name" "$policy"
            case "$2" in
                *:*) plutil -replace "Connections.$index.Port" -string "${2##*:}" "$policy" ;;
            esac
        fi
        return
    done
    echo "error: the policy has no entry for \$($1)" >&2
    exit 1
}

feed="${DAZE_UPDATE_FEED:-}"
substitute DAZE_SYNC_HOST "${DAZE_SYNC_HOST:-}"
substitute DAZE_UPDATE_FEED "${feed%%/*}"
