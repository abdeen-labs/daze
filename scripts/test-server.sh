#!/bin/bash
# Runs the alert server's tests against a Postgres made for them and removed afterward.
# Needs Docker. Arguments go to `cargo test`.
#
#   scripts/test-server.sh
#   scripts/test-server.sh --test server sender::
#
# scripts/test-sync.sh uses this for the client's tests, by setting DAZE_TEST_PACKAGE.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
docker info >/dev/null 2>&1 || { echo "test-server: Docker isn't running" >&2; exit 1; }

container="daze-test-postgres-$$"
cleanup() { docker rm --force "$container" >/dev/null 2>&1 || true; }
trap cleanup EXIT

# In memory and without syncing to disk: nothing in it is worth keeping. Each test has a
# database of its own, and so its own connections.
docker run --detach --name "$container" \
  --publish 127.0.0.1::5432 \
  --tmpfs /var/lib/postgresql \
  --env POSTGRES_USER=daze --env POSTGRES_PASSWORD=throwaway \
  postgres:18 -c fsync=off -c max_connections=500 >/dev/null
address="$(docker port "$container" 5432/tcp | head -n 1)"

# Over TCP, because the image first runs a temporary server that listens only on a socket.
until docker exec "$container" pg_isready --quiet --host 127.0.0.1 --username daze; do
  sleep 0.2
done

DATABASE_URL="postgres://daze:throwaway@${address}/daze" DAZE_PG_CONTAINER="$container" \
  cargo test --package "${DAZE_TEST_PACKAGE:-daze-server}" "$@"
