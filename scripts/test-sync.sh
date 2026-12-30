#!/bin/bash
# Runs the tests of the sync client, and then those of whole devices with engine and sync,
# against the real alert server in the same process, with a Postgres made for them and removed
# afterward. Needs Docker. Arguments go to `cargo test`; with any, name the package first.
#
#   scripts/test-sync.sh
#   scripts/test-sync.sh daze-sync --test sync removal::
#   scripts/test-sync.sh daze-app --test app alerts::
set -euo pipefail

packages=(daze-sync daze-app)
if [ $# -gt 0 ]; then
  packages=("$1")
  shift
fi
for package in "${packages[@]}"; do
  DAZE_TEST_PACKAGE="$package" "$(dirname "${BASH_SOURCE[0]}")/test-server.sh" \
    --features server-tests "$@"
done
