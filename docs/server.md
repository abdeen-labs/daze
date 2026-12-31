# Alert server

`crates/daze-server` stores encrypted device records, relays change notifications, and pushes due alerts through APNs. `crates/daze-proto` defines its HTTP and push protocol. The server runs as a single process backed by Postgres and supports multiple concurrent instances.

## Configuration

All configuration is read from environment variables. See [`.env.example`](../crates/daze-server/.env.example) for defaults.

| Variable | Required | Description |
| --- | --- | --- |
| `DATABASE_URL` | yes | Postgres connection URL (tested with Postgres 18). Migrations run automatically on startup. |
| `PUBLIC_HOST` | yes | Hostname devices sign requests against. If it does not match the app's configured host, requests fail with `bad_signature`. |
| `APNS_KEY`, `APNS_KEY_ID`, `APNS_TEAM_ID` | unless `PUSH=off` | APNs signing key (contents of the `.p8` file), key ID, and Apple team ID. Required at startup unless `PUSH=off`. |
| `APNS_TOPIC` | no | App bundle ID (`dev.abdeen.calendar`). For development tokens, the server appends `.debug` to match debug builds. |
| `PUSH` | no | Set to `off` to disable push delivery. |
| `INVITES_REQUIRED` | no | Set to `off` to allow account creation without an invite code. |
| `CLIENT_ADDRESS_HEADER` | behind a proxy | Header containing the client IP address. See [Client IP addresses](#client-ip-addresses). |
| `PORT` | no | Listen port (default `8080`; set automatically by Railway). |
| `RUST_LOG` | no | Log level (`error`, `warn`, `info`, `debug`, or `trace`). No level logs plaintext content, tokens, or IP addresses. |

## Running locally

```sh
docker run --rm --detach --name daze-postgres -p 127.0.0.1:5433:5432 \
  -e POSTGRES_USER=daze -e POSTGRES_PASSWORD=local postgres:18

export DATABASE_URL=postgres://daze:local@127.0.0.1:5433/daze
cargo run -p daze-server -- create-invite
PUBLIC_HOST=localhost:8080 PUSH=off cargo run -p daze-server
```

To point a debug macOS build at the local server, pass `-DazeLocalSyncHost`:

```sh
open -g -n apple/build/Build/Products/Debug/Daze.app --args -DazeLocalSyncHost localhost:8080
```

This launch mode uses an isolated database and Keychain namespace and disables iCloud calendars and reminders, so it starts empty and does not affect real calendars. It accepts only localhost addresses and is available only in debug builds; a release build terminates immediately if launched with this argument.

Prefixing `xcodebuild … test` with `TEST_RUNNER_DAZE_LOCAL_SYNC_HOST=localhost:8080` runs the app's live-server integration tests (which are skipped otherwise). This requires `INVITES_REQUIRED=off`.

## Configuring the server host

The build setting `DAZE_SYNC_HOST` specifies the server hostname without `https://`. Set it in `apple/Config/Local.xcconfig` (git-ignored). When unset, sync is disabled. The macOS build also embeds this hostname in the Little Snitch Internet Access Policy.

`create-invite` prints a new invite code once. Only its hash is stored, so a lost code cannot be recovered; generate a new one instead.

## Signing the Mac app

Release builds of the Mac app require a Mac provisioning profile for `dev.abdeen.calendar` because they store keys in the data protection keychain; without one, signing fails. Xcode generates the profile when automatic signing is enabled. Debug builds do not require one and use the login keychain.

## Signing the iPhone app for push notifications

The iOS Simulator does not require push signing. To run on a physical iPhone, the Apple developer team configured in `Local.xcconfig` needs:

| Resource | Configuration |
| --- | --- |
| App ID `dev.abdeen.calendar` | Push Notifications capability enabled |
| App ID `dev.abdeen.calendar.notifications` | No capabilities required |
| App IDs `dev.abdeen.calendar.debug` and `dev.abdeen.calendar.debug.notifications` | Same capabilities, for debug builds |
| An APNs key | Used for the server's `APNS_KEY`; topic is `dev.abdeen.calendar` |

Keychain access groups do not require portal registration; they are prefixed with the team ID and declared in the entitlement files. The main app uses its own group plus `dev.abdeen.calendar.shared` (`dev.abdeen.calendar.debug.shared` in debug builds); the notification extension only accesses the shared group, where the app stores alert decryption keys.

`DAZE_PUSH_ENVIRONMENT` is `development` for debug builds and `production` for release builds. The app reports its token's environment to the server.

`xcrun simctl push` displays a notification and lets you test action buttons, but it bypasses the notification service extension, so the title remains "Upcoming event".

## Tests

`scripts/test-server.sh` starts a temporary Postgres container, runs `cargo test -p daze-server` against it, and removes the container.

To test against an existing Postgres instance, set `DATABASE_URL` (using a role permitted to create databases) and `DAZE_PG_CONTAINER` (the container name used by a test that runs `pg_dump`). Each test creates and drops its own database.

**Without `DATABASE_URL`, these tests fail rather than skip**, including as part of `cargo test --workspace`.

Client tests can embed the server in-process: depend on `daze-server` with the `testing` feature and see `daze_server::testing` and `tests/server/common.rs`.

## Alert delivery

Every second, each server instance queries for due alerts, leases a batch for 60 seconds, and delivers them. Leases prevent other instances from processing the same alert. Failed deliveries retry with exponential backoff (2 s, 4 s, 8 s, up to 5 minutes) until the event ends.

- **Per-account concurrency limits:** Each instance caps in-flight APNs requests at 16 per account so a backlog in one account cannot delay others.
- **Multiple instances:** Overlapping instances (such as during a deploy) share delivery work without sending duplicate alerts.
- **Graceful shutdown (`SIGTERM`):** Stops claiming new alerts and finishes in-flight requests within 25 seconds, allowing another instance to continue without interruption.
- **Crash recovery:** No alerts are lost. Unfinished leases expire after 60 seconds and are claimed by another instance. Only an alert already in flight to APNs can be sent twice; on iPhone the second delivery replaces the first and may replay the notification sound.
- **Downtime:** While no instance is running, due alerts remain queued. They are delivered late if the event is still ongoing, and dropped once it has ended.

See the module documentation in `crates/daze-server/src/sender.rs` for a detailed breakdown of crash boundaries.

Database migrations must remain backward-compatible with the previous server version because both versions run concurrently during deployments.

## Client IP addresses

The server rate-limits requests by client IP address. Behind a reverse proxy, it reads the client address from a header. Set `CLIENT_ADDRESS_HEADER` only when all of the following hold:

- **The proxy sets the header on every request.** It may overwrite any client-supplied value or append its own value (comma-separated on the same header or on a new header line). The server reads only the last value.
- That value is a plain IP address without a port.
- **The server is unreachable except through the proxy.**

If the last value is not a valid IP address, the server ignores the header and attributes the request to the proxy's address. All clients then share a single rate limit, so unexpected `429` responses can indicate a misconfigured header. IPv6 clients are grouped by `/56` prefix.

Railway [documents](https://docs.railway.com/networking/public-networking/specs-and-limits) `X-Real-IP` as the client IP header, but **does not specify how it handles a client-supplied header**. Verify this after the first deploy and whenever Railway updates its edge proxy by sending 1,500 requests with distinct spoofed addresses:

```sh
seq 1500 | xargs -P 50 -I N curl -s -o /dev/null -w '%{http_code}\n' \
  -H 'X-Real-IP: 2001:db8:N::1' https://YOUR-HOST/v1/account | sort | uniq -c
```

Seeing `429` responses confirms the requests were attributed to one client. If all responses are `401`, the spoofed header was trusted. In that case, unset `CLIENT_ADDRESS_HEADER` (falling back to a shared rate limit) until a trusted header is available. Rate limits only throttle brute-force attempts and floods; request signature verification does not depend on them.
