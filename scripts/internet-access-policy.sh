#!/bin/sh
# Embeds the Little Snitch Internet Access Policy in the macOS app bundle. Run by the Daze
# target's "Add Internet Access Policy" build phase.
#
# Xcode expands build settings only in Info.plist, so this script substitutes DAZE_SYNC_HOST
# into the policy and omits the sync server entry when DAZE_SYNC_HOST is unset.
set -eu

[ "$PLATFORM_NAME" = macosx ] || exit 0

policy="$SCRIPT_OUTPUT_FILE_0"
host="${DAZE_SYNC_HOST:-}"

mkdir -p "$(dirname "$policy")"
cp "$SCRIPT_INPUT_FILE_0" "$policy"

index=0
while entry=$(plutil -extract "Connections.$index.Host" raw "$policy" 2>/dev/null); do
    if [ "$entry" = '$(DAZE_SYNC_HOST)' ]; then
        if [ -z "$host" ]; then
            plutil -remove "Connections.$index" "$policy"
        else
            # Little Snitch does not match a host with a port suffix or uppercase letters.
            name=$(printf %s "${host%:*}" | tr '[:upper:]' '[:lower:]')
            plutil -replace "Connections.$index.Host" -string "$name" "$policy"
            case "$host" in
                *:*) plutil -replace "Connections.$index.Port" -string "${host##*:}" "$policy" ;;
            esac
        fi
        exit 0
    fi
    index=$((index + 1))
done

echo "error: the policy has no entry for \$(DAZE_SYNC_HOST)" >&2
exit 1
