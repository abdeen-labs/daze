# The alert server

`crates/daze-server` stores what devices encrypted, tells them what changed, and pushes each
alert through Apple when it is due. `crates/daze-proto` is its API. It is one process that needs
only Postgres, and several can run side by side.

## Settings

All come from environment variables. [`.env.example`](../crates/daze-server/.env.example) lists
them with their defaults.

| Variable | Needed | What it is |
| --- | --- | --- |
| `DATABASE_URL` | yes | Postgres; tested with version 18. The server creates and updates its tables when it starts. |
| `PUBLIC_HOST` | yes | The host name devices sign requests for. If it differs from the one in the app, every request is refused as `bad_signature`. |
| `APNS_KEY`, `APNS_KEY_ID`, `APNS_TEAM_ID` | unless `PUSH=off` | Apple's push key (the text of the `.p8` file), its ID and the team's. The server doesn't start without them. |
| `APNS_TOPIC` | no | The app's bundle ID, `dev.abdeen.calendar`. |
| `PUSH` | no | `off` sends no pushes at all. |
| `INVITES_REQUIRED` | no | `off` lets anyone create an account. |
| `CLIENT_ADDRESS_HEADER` | behind a proxy | See [below](#the-clients-address). |
| `PORT` | no | 8080. Railway sets it. |
| `RUST_LOG` | no | `error`, `warn`, `info`, `debug` or `trace`. No level logs content, tokens or addresses. |

## Running it locally

```sh
docker run --rm --detach --name daze-postgres -p 127.0.0.1:5433:5432 \
  -e POSTGRES_USER=daze -e POSTGRES_PASSWORD=local postgres:18

export DATABASE_URL=postgres://daze:local@127.0.0.1:5433/daze
cargo run -p daze-server -- create-invite
PUBLIC_HOST=localhost:8080 PUSH=off cargo run -p daze-server
```

To use it from a debug build of the Mac app, name it at launch:

```sh
open -g -n apple/build/Build/Products/Debug/Daze.app --args -DazeLocalSyncHost localhost:8080
```

Such a run has its own database and Keychain items, so it starts without any calendars and
nothing in it reaches your real ones. Plain HTTP works only to this computer.

`TEST_RUNNER_DAZE_LOCAL_SYNC_HOST=localhost:8080` in front of `xcodebuild … test` also runs
the app's tests against it, which are skipped otherwise. They need `INVITES_REQUIRED=off`.

## Naming the server in the app

The build setting `DAZE_SYNC_HOST` is the server's host name, without `https://`. Set it in
`apple/Config/Local.xcconfig`, which git ignores. Without it the app has no sync.

`create-invite` prints a new code once. Only its hash is stored, so a lost code can't be looked
up; make another.

## Signing the iPhone app for pushes

The simulator needs none of this. To run on an iPhone, the Apple developer team in
`Local.xcconfig` needs:

| | |
| --- | --- |
| App ID `dev.abdeen.calendar` | with the Push Notifications capability |
| App ID `dev.abdeen.calendar.notifications` | no capabilities |
| An APNs key | for the server's `APNS_KEY`; its topic is `dev.abdeen.calendar` |

Keychain groups need no registration: they begin with the team ID, and the entitlement files
name them. The app has its own group and `dev.abdeen.calendar.shared`; the notification extension
has only the shared one, where the app keeps the keys that open alerts.

`DAZE_PUSH_ENVIRONMENT` is `development` for debug builds and `production` for release builds. The
app tells the server which one its token belongs to.

`xcrun simctl push` shows a notification and lets you try its buttons, but it doesn't run the
extension, so the title stays "Upcoming event".

## Tests

`scripts/test-server.sh` starts a Postgres container, runs all of `cargo test -p daze-server`
against it, and removes it.

To use a Postgres that is already running, set `DATABASE_URL` to it, with a user who may create
databases, and `DAZE_PG_CONTAINER` to its container, in which one test runs `pg_dump`. Each test
makes a database of its own and drops it.

**Without `DATABASE_URL` these tests fail and aren't skipped**, also as part of
`cargo test --workspace`.

Client tests can run the server in their own process: depend on `daze-server` with the `testing`
feature and see `daze_server::testing`, and `tests/server/common.rs` for how it is put together.

## How alerts are sent

Every second each instance looks for alerts that are due, claims some for 60 seconds, and sends
them. A claim keeps other instances away. Refused pushes are tried again after 2 seconds, then 4,
8 and so on up to 5 minutes, until the event is over.

- **Accounts take turns.** One account has at most 16 alerts on their way to Apple at a time from each instance, so a
  pile of alerts in one delays nobody else's.
- **Two instances at once**, as during a deploy, share the work and don't send an alert twice.
- **A normal stop** (`SIGTERM`) finishes the requests under way, within 25 seconds, and sends
  nothing new. The other instance goes on without a gap.
- **A crash** loses no alert. What the instance had claimed is taken over when its 60 seconds are
  up. Only an alert that was already on its way to Apple can go out a second time; it replaces
  the first on the iPhone and may make the sound again.
- **While no instance runs**, alerts wait. They are sent late if their event is still going on,
  and not at all after that.

The module documentation of `crates/daze-server/src/sender.rs` goes through every point at which
a process can die.

A migration must leave the previous version working, because both run for a moment.

## The client's address

The server limits requests by address, and behind a proxy it only knows the client's from a
header. Set `CLIENT_ADDRESS_HEADER` to one for which all of this holds:

- **The proxy writes the header on every request.** It may replace what the client sent, or add
  its own value at the end, on the same line after a comma or on a new one. The server takes the
  last value only.
- That value is a plain IP address, without a port.
- **Nobody can reach the server except through the proxy.**

If the last value isn't an address, the server ignores the header and counts the request as the
proxy's own. Then all clients share one limit, so too many `429` answers can mean that the header
is wrong. IPv6 clients count by their `/56`, since one household usually has a whole one.

Railway [documents](https://docs.railway.com/networking/public-networking/specs-and-limits)
`X-Real-IP` as the client's address. It **doesn't say what happens to one that the client sent**,
so check that once after the first deploy, and again if Railway changes its edge. This sends
1,500 requests that each claim another address:

```sh
seq 1500 | xargs -P 50 -I N curl -s -o /dev/null -w '%{http_code}\n' \
  -H 'X-Real-IP: 2001:db8:N::1' https://YOUR-HOST/v1/account | sort | uniq -c
```

`429` among the answers is right: they were counted as one client. If all are `401`, the made-up
addresses were believed. Then remove the variable, which makes all clients share one limit, until
there is a header to rely on. The limits only slow down guessing and floods; no signature check
depends on them.
