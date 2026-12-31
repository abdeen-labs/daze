#!/bin/sh
# Puts the Internet Access Policy, which Little Snitch reads, in the Mac app. Run by the Daze
# target's "Add Internet Access Policy" build phase.
#
# The sync server's host is a build setting that isn't in the repository, and Xcode only fills
# build settings into Info.plist, so this fills it in. A build without a server leaves it out.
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
            # Little Snitch never matches a host written with a port or capital letters.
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
