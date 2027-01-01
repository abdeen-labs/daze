#!/bin/sh
# Embeds the Little Snitch Internet Access Policy in the macOS app bundle. Invoked by the Daze
# target's "Add Internet Access Policy" build phase.
#
# Xcode expands build settings only in Info.plist, so this script substitutes the sync server host
# (DAZE_SYNC_HOST) and update feed host (DAZE_UPDATE_FEED) into the policy, removing any entry whose
# setting is empty.
set -eu

[ "$PLATFORM_NAME" = macosx ] || exit 0

policy="$SCRIPT_OUTPUT_FILE_0"

mkdir -p "$(dirname "$policy")"
cp "$SCRIPT_INPUT_FILE_0" "$policy"

# substitute <setting> <host[:port]>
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
            # Little Snitch requires lowercase hostnames without a port suffix.
            name=$(printf %s "${2%:*}" | tr '[:upper:]' '[:lower:]')
            plutil -replace "Connections.$index.Host" -string "$name" "$policy"
            case "$2" in
                *:*) plutil -replace "Connections.$index.Port" -string "${2##*:}" "$policy" ;;
            esac
        fi
        return
    done
    echo "error: policy is missing entry for \$($1)" >&2
    exit 1
}

feed="${DAZE_UPDATE_FEED:-}"
substitute DAZE_SYNC_HOST "${DAZE_SYNC_HOST:-}"
substitute DAZE_UPDATE_FEED "${feed%%/*}"
