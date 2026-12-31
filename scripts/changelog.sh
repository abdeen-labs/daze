#!/bin/bash
# Prints the release notes of one version: the Markdown under its "## [<version>] - <date>"
# heading in CHANGELOG.md, without HTML comments. Fails if the version has no notes.
#
#   scripts/changelog.sh <version> [CHANGELOG.md]
set -euo pipefail

version="${1:?usage: changelog.sh <version> [CHANGELOG.md]}"
changelog="${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/CHANGELOG.md}"

notes="$(awk -v heading="## [$version]" '
  /^## / { inside = index($0, heading) == 1; next }
  inside
' "$changelog" | perl -0777 -pe 's/<!--.*?-->\n?//gs; s/\A\s+//; s/\s+\z//')"

[[ -n "$notes" ]] || { echo "changelog: no notes for $version in $changelog" >&2; exit 1; }
printf '%s\n' "$notes"
