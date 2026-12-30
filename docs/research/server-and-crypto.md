# Alert server, crypto crates, APNs and Railway (researched 2026-12-29)

## Act on these first

- Railway Config as Code (`railway.toml` / `railway.json`) is deprecated and stops being read on **2027-01-01**, three days from now. New services cannot opt in. Do not write one.
- Security floors to check in `Cargo.lock`: `rustls >= 0.23.46` (several 2026 advisories), `curve25519-dalek >= 5.1.0` (RUSTSEC-2026-0620, AVX-512 arithmetic bug), `jsonwebtoken >= 10.3.0`.
- APNs documents no dedup on `apns-id`, so exactly-once delivery cannot be guaranteed (section 5).

## 1. Versions and a compatible set

Latest stable: axum 0.8.9, tokio 1.55.1, tower-http 0.7.1, sqlx 0.9.1 (MSRV 1.94), reqwest 0.13.6 (released 2026-12-29), rustls 0.23.49 (0.24 is dev only), serde 1.0.230, chacha20poly1305 0.11.0, aead 0.6.1, hkdf 0.13.0, sha2 0.11.3, hmac 0.13.0, hpke 0.15.3, ed25519-dalek 3.0.0, x25519-dalek 3.0.0, curve25519-dalek 5.1.1, rand 0.10.5, rand_core 0.10.1, getrandom 0.4.4, zeroize 1.9.2, subtle 2.6.1, jsonwebtoken 12.0.0, rustls-platform-verifier 0.7.1.

All of the latest versions form one coherent generation: `rand_core 0.10`, `digest 0.11`, `aead 0.6`, `getrandom 0.4`. This comes from crates.io dependency metadata.

```toml
axum = "0.8"
tokio = { version = "1", features = ["macros","rt-multi-thread","net","time","signal","sync"] }
tower-http = { version = "0.7", features = ["trace","limit","timeout"] }
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio","tls-rustls-aws-lc-rs","postgres","macros","migrate","uuid","chrono"] }
reqwest = { version = "0.13", default-features = false, features = ["rustls","http2","json","form","query"] }
serde = { version = "1", features = ["derive"] }
chacha20poly1305 = "0.11"
hkdf = "0.13"
sha2 = "0.11"
hmac = "0.13"
hpke = { version = "0.15", default-features = false, features = ["alloc","getrandom","x25519","chacha"] }
ed25519-dalek = "3"
getrandom = "0.4"
zeroize = "1"
subtle = "2"
jsonwebtoken = { version = "12", features = ["aws_lc_rs"] }
```

Combinations that fail (type or trait mismatch once values cross crates):

- rand 0.8/0.9 RNGs (rand_core 0.6/0.9) passed to hpke 0.15 or dalek 3.
- hkdf 0.12 with sha2 0.11, or hkdf 0.13 with sha2 0.10. Same rule for hmac.
- chacha20poly1305 0.10 (aead 0.5, `generic-array`) mixed with aead 0.6 types.
- ed25519-dalek or x25519-dalek 2.x keys or RNGs with this set.
- hpke 0.13 uses rand_core 0.9. Most older tutorials also use pre-0.15 names.

Notes:

- You probably don't need `rand` or a direct `x25519-dalek`. Use `getrandom::fill` and hpke's own KEM key types.
- In hmac 0.13, `new_from_slice` needs `KeyInit` in scope.
- tower-http 0.7 works beside axum 0.8, which has no runtime dependency on it.

## 2. hpke (rozbb/rust-hpke)

- Maintained: 0.15.3 on 2026-12-13, 8 open issues, about 22M recent downloads. OSV returned no advisories for the crate.
- **No paid audit.** The README cites only a Cloudflare internal review of version 0.8.
- Suite: `X25519HkdfSha256` + `HkdfSha256` + `ChaCha20Poly1305` (RFC 9180 IDs 0x0020 / 0x0001 / 0x0003).
- Mode (recommendation): Base mode, plus an Ed25519 signature over `enc || ct || recipient_pk` if the recipient must know which device sent it. Auth mode works if the sender has a long-term X25519 key, but it has key-compromise impersonation limits (RFC 9180 section 9.1).

```rust
use hpke::{aead::ChaCha20Poly1305, kdf::HkdfSha256, kem::X25519HkdfSha256 as Kem,
    Deserializable, Kem as _, OpModeR, OpModeS, Serializable,
    single_shot_open, single_shot_seal};

let (sk, pk) = Kem::gen_keypair();
let info = b"daze/account-key/v1";

let (enc, ct) = single_shot_seal::<ChaCha20Poly1305, HkdfSha256, Kem>(
    &OpModeS::Base, &pk, info, &account_key, aad)?;

let pt = single_shot_open::<ChaCha20Poly1305, HkdfSha256, Kem>(
    &OpModeR::Base, &sk, &enc, info, &ct, aad)?;
// wire: enc.to_bytes() is 32 bytes, ct is 48; <Kem as hpke::Kem>::EncappedKey::from_bytes(..)
// Auth mode: OpModeS::Auth((sender_sk, sender_pk)) / OpModeR::Auth(sender_pk)
```

## 3. reqwest + rustls

- 0.13 feature names: `rustls` (formerly `rustls-tls`; now the default via `default-tls`), `rustls-no-provider`, and `native-tls`. The old root-store features are gone. `query` and `form` are now opt-in. If you disable default features, keep `http2` for APNs.
- The default provider is **aws-lc-rs**, and `rustls-platform-verifier` is used by default.
- iOS: keep aws-lc-rs. Its docs list `aarch64-apple-ios` and `aarch64-apple-ios-sim` as build- and test-covered. Non-FIPS builds need only a C compiler (no CMake or bindgen). ring's last release was 2025-03.
- **Unverified (from memory):** set `IPHONEOS_DEPLOYMENT_TARGET` explicitly for cargo builds, to avoid C object and linker version mismatches. Build both targets early.
- Keep the platform verifier on Apple platforms. It honors OS trust, distrust and revocation decisions.
- On Linux it reads the system CA bundle, so the runtime image needs `ca-certificates`.
- Keep a single provider. With both ring and aws-lc-rs enabled in rustls, config builders can panic unless you call `install_default()`. That is why sqlx uses `tls-rustls-aws-lc-rs` above; plain `tls-rustls` means ring.

## 4. APNs

**Call it directly with reqwest.** `a2` 0.10.0 dates from 2024-05 and pins rustls 0.22, hyper-rustls 0.26 and thiserror 1. Its repo (now reown-com/a2) was last pushed 2026-01 and has 24 open issues.

For the JWT, use `jsonwebtoken` 12 with `aws_lc_rs`:

```rust
let key = EncodingKey::from_ec_pem(p8_pem)?;
let mut h = Header::new(Algorithm::ES256);
h.kid = Some(key_id);
let jwt = encode(&h, &Claims { iss: team_id, iat: now_secs }, &key)?;
```

Request essentials:

- HTTP/2, TLS 1.2+, `POST /3/device/<hex token>`, `authorization: bearer <jwt>`.
- Hosts: `api.push.apple.com` (production), `api.sandbox.push.apple.com` (development), port 443 or 2197.
- `apns-topic`: the bundle ID (required).
- `apns-push-type`: `alert` or `background`; required on watchOS, recommended elsewhere.
- `apns-priority`: 10, 5 or 1. Background pushes must use 5.
- `apns-expiration`: epoch seconds; 0 means one attempt with no storage. Storage is at most 30 days.
- `apns-collapse-id`: at most 64 bytes.
- `apns-id`: a lowercase canonical UUID.
- APNs stores only one undelivered notification per bundle ID for an offline device, usually the latest. Alerts can therefore be lost, so clients need a sync path.
- Token refresh: no more than once per 20 minutes and no less than once per 60. Cache it and regenerate at about 40 to 50 minutes. Reuse the connection.
- Payload: 4096 bytes (VoIP 5120), uncompressed. Base64 ciphertext counts against it.
- Notification service extension: needs `aps.mutable-content: 1` **and** an `alert` with a title, subtitle or body, and alerts must be enabled. It has about 30 s. If it fails, the original content is shown, so make the placeholder safe. **Unverified for macOS:** Apple's page is worded for iOS.
- Background pushes: low priority, not guaranteed, throttled. Apple says not to send more than two or three per hour.

Errors:

- Delete the token on 410 `Unregistered` or 410 `ExpiredToken`. The 410 body has a `timestamp`; if the token was re-registered after it, keeping it is recommended (a recommendation, not an Apple rule).
- 400 `BadDeviceToken`: do not retry, and delete after ruling out a sandbox/production mismatch.
- `DeviceTokenNotForTopic`: do not retry; it usually points to a configuration bug.
- Retry 5xx after a delay (Apple says 15 minutes, with backoff), which matters for time-sensitive alerts.
- 403 `ExpiredProviderToken` means refresh the JWT.
- 429 `TooManyProviderTokenUpdates` means you refresh too often.

## 5. Delivery across overlapping instances

Use one row per (alert, device) and claim with a lease in a single statement:

```sql
UPDATE delivery SET lease_until = now() + interval '30 seconds',
       lease_token = $1, attempts = attempts + 1
WHERE id IN (
  SELECT id FROM delivery
  WHERE sent_at IS NULL AND send_at <= now()
    AND (lease_until IS NULL OR lease_until < now())
  ORDER BY send_at LIMIT 100
  FOR UPDATE SKIP LOCKED)
RETURNING id, apns_id, ...;
-- commit, then send with no transaction open, then:
UPDATE delivery SET sent_at = now() WHERE id = $1 AND lease_token = $2;
```

- Keep the HTTP timeout well under the lease.
- Store `apns_id` on the row when it is created, so retries reuse it.
- This is at-least-once. A crash or timeout after APNs accepts but before the update commits causes a resend.
- **Apple documents no dedup on `apns-id`.** It is only described as an identifier for tracking and errors.
- `apns-collapse-id` merges notifications shown to the user, and becomes `UNNotificationRequest.identifier`. Set it to the delivery or alert UUID so a duplicate replaces the first. This is not suppression of delivery. **Unverified:** a duplicate may still sound again.
- **Unverified (from memory):** suppressing a duplicate in the extension needs Apple's notification filtering entitlement.

## 6. sqlx

- Use `sqlx::migrate!()` and run it at startup. Migrations are embedded in the binary. Add a `build.rs` with `println!("cargo:rerun-if-changed=migrations");`.
- Old and new instances share the schema during a deploy, so use expand/contract migrations. **Unverified (from memory):** an old binary restarted after a newer migration may refuse to start unless `ignore_missing` is set.
- Recommendation: **runtime `sqlx::query` / `query_as`** plus integration tests against a real Postgres in CI (`#[sqlx::test]`). CI and Railway then need no database at build time, and you need no `sqlx-cli`.
- Alternative: macros with a committed `.sqlx/` (`cargo sqlx prepare --workspace`, `SQLX_OFFLINE=true`, `prepare --check` in CI). You get compile-time checks but must maintain the cache.
- 0.9 breaking change: `query*()` accepts only `&'static str` or `AssertSqlSafe(..)`.

## 7. Railway

- **Build.** Railpack is the default, and a root `Dockerfile` is used automatically if present. Recommendation: a multi-stage Dockerfile with an explicit toolchain, `cargo build --release --locked -p <server>`, and a slim Debian runtime with `ca-certificates`. The Rust image already has the C compiler aws-lc-sys needs.
  - If you use Railpack instead: it defaults to Rust 1.98 unless `rust-toolchain.toml`, `rust-version` or similar says otherwise. Choose the workspace package with `RAILPACK_CARGO_WORKSPACE`. **Unverified:** this variable name is inferred from the provider source.
- **Settings as code.** Use `.railway/railway.ts` (generally available, applied by the Railway CLI) or set values in the dashboard.
- **Health check.** An HTTP path such as `/health` returning 2xx on `PORT`. Default timeout is 300 s. Allow the host `healthcheck.railway.app`. Checks continue after the deploy goes live.
- **Overlap.** `RAILWAY_DEPLOYMENT_OVERLAP_SECONDS` and `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` both default to 0.
  - The old deployment stays active until the new one passes its health check. **Inference:** both schedulers run during that window even with overlap 0.
  - Set draining to about 20 s and handle SIGTERM: stop claiming and finish in-flight sends.
- **Database.** Set `DATABASE_URL=${{Postgres.DATABASE_URL}}` on the app service, using your actual Postgres service name. It uses the private network.
- **Always-on.** Leave Serverless disabled. A 1 s database poll counts as outbound traffic and would keep it awake anyway.
- **Restarts.** The default is On Failure with 10 retries. `Always` is available on paid plans.

## 8. Google Calendar push

- Google sends a POST with **no body**.
- Always present: `X-Goog-Channel-ID`, `X-Goog-Message-Number` (increasing, not sequential), `X-Goog-Resource-ID`, `X-Goog-Resource-State` (`sync`, `exists`, `not_exists`), `X-Goog-Resource-URI`.
- Only if set: `X-Goog-Channel-Token` (at most 256 chars), `X-Goog-Channel-Expiration` (human-readable date).
- URL: HTTPS with a valid certificate (not self-signed, untrusted, revoked or mismatched).
- **Domain verification is no longer required**, per Google API Console Help (undated). **Unverified:** a Cloud Resource Manager doc reportedly still says otherwise (seen only in a search summary).
- Lifetime: default TTL 604800 s (7 days); the reference states no maximum. There is no auto-renewal. Call `watch` again with a new `id` (at most 64 chars) before expiry, and expect both channels to overlap. Stop one with `channels/stop` using `id` and `resourceId`.
- Respond with 200, 201, 202, 204 or 102. 500, 502, 503 and 504 are retried with backoff; other codes count as failures. Recommendation: reply quickly and fetch changes asynchronously.
- Verify the token in constant time, and also check the channel ID and resource ID. The initial `sync` can arrive before the `watch` response.

## Sources

- https://crates.io/api/v1/crates/ (per-crate versions and dependencies)
- https://api.osv.dev/v1/query
- https://github.com/rozbb/rust-hpke (README, CHANGELOG, `src/single_shot.rs`, `src/op_mode.rs`, `examples/client_server.rs`)
- https://github.com/RustCrypto/AEADs
- https://github.com/seanmonstar/reqwest/blob/master/CHANGELOG.md
- https://github.com/aws/aws-lc-rs/tree/main/book/src (`platform_support.md`, `requirements/apple.md`)
- https://github.com/rustls/rustls-platform-verifier
- https://github.com/reown-com/a2
- https://github.com/Keats/jsonwebtoken
- https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns
- https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns
- https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns
- https://developer.apple.com/documentation/usernotifications/modifying-content-in-newly-delivered-notifications
- https://developer.apple.com/documentation/usernotifications/pushing-background-updates-to-your-app
- https://developer.apple.com/documentation/usernotifications/unnotificationrequest/identifier
- https://www.postgresql.org/docs/current/sql-select.html
- https://github.com/launchbadge/sqlx (CHANGELOG, sqlx-cli README)
- https://docs.rs/sqlx/0.9.1/sqlx/macro.migrate.html
- https://docs.railway.com/builds/dockerfiles
- https://docs.railway.com/builds/railpack
- https://docs.railway.com/config-as-code/reference
- https://docs.railway.com/infrastructure-as-code
- https://docs.railway.com/deployments/healthchecks
- https://docs.railway.com/deployments/deployment-teardown
- https://docs.railway.com/variables/reference
- https://docs.railway.com/deployments/serverless
- https://docs.railway.com/deployments/restart-policy
- https://docs.railway.com/databases/postgresql
- https://github.com/railwayapp/railpack (`core/providers/rust/rust.go`, Rust language doc)
- https://developers.google.com/workspace/calendar/api/guides/push
- https://developers.google.com/workspace/calendar/api/v3/reference/events/watch
- https://support.google.com/googleapi/answer/7072069
