# Google Calendar API and OAuth (researched 2026-12-29)

Based on official Google pages. Text is paraphrased except for one short quote, so reread the cited page where exact wording matters. **UNVERIFIED** marks anything not confirmed from a primary page. Bracketed keys and `CAL/...` paths are expanded under [Sources](#sources).

## 1. Personal mode

- Personal mode exists. It is a third **user type** beside External and Internal, not a publishing status. Publishing status applies only to External [AUD].
- Only the Google Account that created the app can authorize it. Project Owners and Editors using other accounts cannot. Other accounts get `client_user_mismatch` [AUD, SETUP].
- No verification, no user cap, no 7-day token expiry, no unverified-app screen [AUD].
- The choice is one-time: "it cannot be changed to External or Internal" [AUD]. Existing External or Internal projects cannot become Personal. Going public needs a new project.
- Setup: onboarding page `https://console.cloud.google.com/auth/overview/personal`. It offers Web, Android, iOS, and Desktop client types, and lets you pick an existing Personal project again [SETUP].
- iOS and Desktop clients in one Personal project, same user on both: **not stated explicitly**. The pages imply it (the creator can authorize the project's clients, plural, and an existing project can be reused with another app type).
- Do not select "Use this client for an AI-powered agent" for this app. It is meant for agent clients.
- Sensitive scopes need no verification. Restricted scopes may still need admin configuration on Workspace accounts.

Other audience settings:

| Setting | Who | Notes |
| --- | --- | --- |
| External, Testing | Up to 100 listed test users | Warning screen. Authorization and refresh token expire after 7 days, except when only `openid`, email, and profile scopes are requested [AUD, OAUTH]. |
| External, In production | Any Google Account | Unverified sensitive or restricted scopes show the unverified screen, with a lifetime cap of 100 new users per project that cannot be reset [AUD]. |
| Internal | Organization members only | Others get `org_internal`. |

Personal-use apps do not count as "production" under Google's policies. Production apps require separate projects from development and testing [POLICY].

## 2. Native app OAuth

### Endpoints

- Authorization: `https://accounts.google.com/o/oauth2/v2/auth`
- Token and refresh: `https://oauth2.googleapis.com/token`
- Revocation: `https://oauth2.googleapis.com/revoke?token=...` (POST, `application/x-www-form-urlencoded`; 200 on success, 400 on error)

### Client types and redirects

- **iOS client:** identified by bundle ID (Team ID and App Store ID optional). No client secret. Optional App Check through App Attest [CLIENTS]. The redirect is a custom scheme: the reversed client ID, `com.googleusercontent.apps.<id>:/path`. [NATIVE] also lists reverse-DNS `com.example.app:/path`.
- **Loopback** is blocked for iOS, Android, and Chrome clients, and still supported for Desktop clients [LOOPBACK].
- **macOS with an iOS client is officially supported.** The Google Sign-In guide says iOS and macOS apps must use an iOS-type client with the reversed client ID URL scheme [GSI]. One iOS client for `dev.abdeen.calendar` should therefore serve both platforms.
- `ASWebAuthenticationSession` with a hand-rolled (non-SDK) flow: **UNVERIFIED** on Google pages. It follows from the above, because the redirect is the same custom scheme. Test it.
- **Desktop client:** loopback `http://127.0.0.1:port` or `http://[::1]:port` on a random port. `client_secret` is listed as optional in token and refresh calls. That the token endpoint in practice requires it for Desktop clients comes from background knowledge and is **UNVERIFIED**. Secrets for installed apps are not treated as confidential [OAUTH]. The full secret is shown only at creation [CLIENTS].
- Ambiguity: [NATIVE] has a generic notice that custom URI schemes are no longer supported because of app impersonation, but it sits beside Chrome and Android guidance, and Google's own iOS and macOS SDK guide still requires the scheme. Reading it as Android and Chrome only is an interpretation.
- Out-of-band copy and paste is gone. Embedded web views produce `disallowed_useragent`.
- Claimed HTTPS or universal links for Google installed-app clients: not documented in the pages read.

### PKCE and parameters

- `code_verifier`: 43 to 128 characters from `[A-Za-z0-9-._~]`.
- `code_challenge`, with `code_challenge_method=S256` (the default is `plain` if omitted).
- Authorization parameters: `client_id`, `redirect_uri`, `response_type=code`, `scope`, optional `state`, `login_hint`.
- Token parameters: `client_id`, `client_secret` (optional), `code`, `code_verifier`, `grant_type=authorization_code`, `redirect_uri`.
- Refresh: `grant_type=refresh_token`.

### Refresh tokens

- `access_type=offline` and `prompt=consent`: [NATIVE] says refresh tokens are always returned to installed apps, so neither is needed. The "first authorization only" and "needs offline" behavior belongs to the web server flow [WEB]. [NATIVE] mentions `prompt=consent` only to force a new DPoP-bound refresh token. DPoP is optional and recommended there.
- Granular consent: users may grant only some scopes. Check the returned `scope`.
- `refresh_token_expires_in` appears only when the user grants time-based access.
- Installed apps do not support incremental authorization.
- **Revocation removes all grants for the project, across all clients** [NATIVE]. A sign-out on the Mac that calls revoke would also kill the iPhone's token. Consider only deleting the Keychain item on sign-out.

### When a refresh token stops working (`invalid_grant`)

[OAUTH]

- The user revokes access.
- Six months without use.
- Password change, only if the token has Gmail scopes.
- More than 100 live tokens per account per client ID (the oldest is dropped silently).
- Time-based access expires.
- Admin restriction (`admin_policy_enforced`).
- Cloud session control (Cloud scopes only).
- Testing publishing status (7 days).

Separately, OAuth **clients** unused for six months are deleted automatically. Google emails 30 days before, and deleted clients can be restored for 30 days [CLIENTS].

## 3. Scopes

All are prefixed `https://www.googleapis.com/auth/` [CAL/auth]:

- `calendar`
- `calendar.readonly`
- `calendar.freebusy`
- `calendar.events`
- `calendar.events.readonly`
- `calendar.settings.readonly`
- `calendar.addons.execute`
- `calendar.addons.current.event.read`
- `calendar.addons.current.event.write`
- `calendar.events.owned`
- `calendar.events.owned.readonly`
- `calendar.events.freebusy`
- `calendar.app.created`
- `calendar.calendarlist`
- `calendar.calendarlist.readonly`
- `calendar.calendars`
- `calendar.calendars.readonly`
- `calendar.acls`
- `calendar.acls.readonly`
- `calendar.events.public.readonly`

### Minimal set for a full client

| Need | Scope |
| --- | --- |
| Read and write events (also covers `events.watch`) | `calendar.events` |
| Calendar list, per-user colors, default reminders, subscribe and remove (also covers `colors.get`) | `calendar.calendarlist` |
| Create, delete, and rename calendars, and labels on the Calendars resource | `calendar.calendars` |
| Sharing (owned calendars) | `calendar.acls` |
| Settings | `calendar.settings.readonly` |
| Free/busy | `calendar.freebusy` or `calendar.events.freebusy` |

The single `calendar` scope covers everything but is the broadest, and verification requires the narrowest scopes.

### Sensitivity

- The Calendar docs **do not label** scopes.
- No Calendar scope is on the restricted list [RESTRICTED], so no security assessment applies.
- Google's sensitive-scope page gives reading Calendar events as an example of a sensitive scope [SENSITIVE].
- Per-scope sensitive versus non-sensitive: **UNVERIFIED**. Check the Data Access page in the console. Assume all the scopes above need sensitive-scope verification.

## 4. Sync

[CAL/guides/sync]

### Algorithm

1. Run a full list and follow `nextPageToken`. `nextSyncToken` appears only on the last page. Persist it.
2. Incremental: send the same query plus `syncToken`. If the result is paginated, repeat the same `syncToken` with `pageToken`. Store the new token.
3. On HTTP **410** (`reason: fullSyncRequired`), wipe that collection's store and run a full sync. Causes include token expiry and ACL changes.

- Use the same query parameters on initial and incremental requests. Disallowed combinations return 400.
- Incremental results always include deletions.

### Restrictions by collection

- **`events.list`:** `syncToken` cannot be combined with `iCalUID`, `orderBy`, `privateExtendedProperty`, `q`, `sharedExtendedProperty`, `timeMin`, `timeMax`, or `updatedMin`, and `showDeleted=false` is not allowed. The reference also says all other parameters should match the initial sync, yet the guide's sample passes `timeMin` on the full sync and then only the token. Test a time-windowed initial sync before relying on it.
- **`calendarList.list`:** not allowed with `syncToken`: `minAccessRole`, `showOwnOrganizationOnly`. `showDeleted` and `showHidden` cannot be false. Changes to read-only calendar properties or ACLs do not return the entry.
- **`acl.list`:** `showDeleted` cannot be false. Deleted rules have `role: "none"`.
- **`settings.list`:** supports `syncToken`, with the same 410 handling.

### Paging limits

| Collection | Default `maxResults` | Maximum |
| --- | --- | --- |
| events, instances | 250 | 2500 |
| calendarList, acl, settings | 100 | 250 |

A page may be short or empty while `nextPageToken` exists.

### `showDeleted` and `singleEvents`

- `showDeleted` (default false): with `singleEvents=false`, cancelled instances of recurring events are still returned even when false, but not the underlying recurring event.
- `singleEvents=false` (default): returns recurring masters, one-off events, and exceptions. The client expands RRULEs.
- `singleEvents=true`: returns server-expanded instances and no masters. Infinite series make this large. `orderBy=startTime` requires it, but `orderBy` cannot be combined with sync tokens.
- Recommendation (ours, not Google's): sync masters with `singleEvents=false` and expand in Rust.
- Free/busy-only access behaves as `singleEvents=true`.
- Legacy sync through `updatedMin` is not recommended.

References: CAL/v3/reference/events/list, CAL/v3/reference/calendarList/list, CAL/v3/reference/acl/list, CAL/v3/reference/settings/list

## 5. Concurrency control

[CAL/guides/version-resources]

- `If-Match: <etag>` on update and delete (and patch). A mismatch returns **412**. Refetch, reapply, and retry.
- `If-None-Match: <etag>` on get returns **304** when unchanged.
- Inserts have no conditional form. Supply a client `id` for idempotency: base32hex characters (`a-v`, `0-9`), 5 to 1024 long, unique per calendar. A duplicate returns 409 `duplicate`.
- calendarList etags may not change when read-only fields (calendar properties, ACLs) change.
- **PUT (`events.update`)** replaces the whole resource, so unsent writable fields are lost. Send back the full fetched object. In Rust, round-trip unknown fields (serde `flatten`).
- **PATCH** preserves unsent fields. Arrays are replaced wholesale. Each patch costs 3 quota units, and the docs prefer get followed by update.
- `updated`: read-only last modification time of the main event data. Reminder changes do not change it.
- `sequence`: iCalendar sequence number, writable. The docs say little more. Preserve it on update.
- 410 can also mean deleting an already-deleted event [CAL/guides/errors].

References: CAL/v3/reference/events/patch, CAL/v3/reference/events/update

## 6. Recurring events

[CAL/guides/recurringevents]

- `recurrence[]`: `RRULE`, `EXRULE`, `RDATE`, and `EXDATE` lines (RFC 5545). No `DTSTART` or `DTEND`. Recurring events require `start.timeZone` and `end.timeZone` (IANA names).
- Instances carry `recurringEventId` and `originalStartTime` (a stable identity even if the instance moved) and no `recurrence`.
- A cancelled instance is an exception with `status: "cancelled"`.
- `GET https://www.googleapis.com/calendar/v3/calendars/{calendarId}/events/{eventId}/instances`. Parameters include `originalStart`, `showDeleted`, `timeMin`, `timeMax`, `maxResults`, `pageToken`.
- **This event:** fetch the instance and `PUT` it at `/events/{instanceId}`. To delete it, set `status: "cancelled"`.
- **All events:** modify the parent. The guide warns against doing this instance by instance.
- **This and following:** the current guide **has no splitting recipe**, only the warning. The standard approach is **UNVERIFIED** against a current Google doc:
  1. Add `UNTIL` to the parent's `RRULE`. `UNTIL` is inclusive, so set it just before the target instance's `originalStartTime`. Update the parent.
  2. Insert a new recurring event starting from that instance, adjusting `COUNT` if used.
  - Exceptions after the split are not carried over, and the new series has a new `id` and `iCalUID`.

## 7. Event fields and limits

[CAL/v3/reference/events]

### Reminders and attendees

- `reminders.useDefault`; `reminders.overrides[]` holds at most 5; `method` is `email` or `popup`; `minutes` is 0 to 40320.
- Default reminders live in the calendarList entry's `defaultReminders[]` (also returned by `events.list`).
- `attendees[].responseStatus`: `needsAction`, `declined`, `tentative`, `accepted`. Also `optional`, `comment`, `additionalGuests`, `self`.
- `attendeesOmitted=true` permits updating only your own response. RSVP by patching or updating your attendee entry.
- `sendUpdates`: `all`, `externalOnly`, `none`. The patch page lists `externalOnly` as the default, so always set it explicitly. `sendNotifications` is deprecated.

### Conferences, colors, and labels

- Meet: send `conferenceDataVersion=1` on all modification requests, with `conferenceData.createRequest { requestId, conferenceSolutionKey: { type: "hangoutsMeet" } }`. Check `createRequest.status.statusCode`. Do not reuse conference data across events.
- Colors: `GET https://www.googleapis.com/calendar/v3/colors`. Events use `colorId`. calendarList uses `colorId`, or `backgroundColor` and `foregroundColor` with `colorRgbFormat=true`.
- **Custom event labels (new):** the Calendars resource has `labelProperties.eventLabels[]`, and events have `eventLabelId`, which supersedes `colorId`. It needs `eventLabelVersion=1` on insert, import, patch, and update. With that set, omitting or blanking `eventLabelId` removes the label [CAL/release-notes].

### Display and attachments

- `visibility`: `default`, `public`, `private`, `confidential` (the `confidential` value was not confirmed in this pass: **UNVERIFIED**).
- `transparency`: `opaque` (default) or `transparent`.
- `status`: `confirmed`, `tentative`, `cancelled`.
- `attachments[]`: at most 25; `fileUrl` required; set `supportsAttachments=true`.

### Event types

`eventType`: `default`, `birthday`, `focusTime`, `fromGmail`, `outOfOffice`, `workingLocation`. It cannot change after creation [CAL/guides/event-types, CAL/guides/calendar-status].

- `focusTime`, `outOfOffice`, and `workingLocation` are available only on primary calendars and only to some users. That they are limited to Workspace (work or school) accounts is **UNVERIFIED** on the API pages.
- `focusTimeProperties { autoDeclineMode, declineMessage, chatStatus }`: timed events only, `transparency: opaque`.
- `outOfOfficeProperties { autoDeclineMode, declineMessage }`: timed events only, `transparency: opaque`.
- `workingLocationProperties { type: homeOffice | officeLocation | customLocation, ... }`: requires `visibility: public` and `transparency: transparent`; timed, or all-day spanning exactly one day.
- `birthdayProperties { type, contact, customTypeName }`: all-day, yearly. The API creates only type `birthday`. Editable: `colorId`, `summary`, `reminders`, and dates (with limits).
- `fromGmail`: cannot be created. Editable fields are limited to `colorId`, `reminders`, `visibility`, `transparency`, `status`, `attendees`, and extended properties. Can be deleted.

### Extended properties

`extendedProperties.private` and `.shared`: keys up to 44 characters, values up to 1024, at most 300 properties totaling 32 kB per event [CAL/guides/extended-properties].

## 8. Push notification channels

[CAL/guides/push]

- Watch methods: `POST https://www.googleapis.com/calendar/v3/calendars/{calendarId}/events/watch` and `.../users/me/calendarList/watch`, plus ACL and settings watch.
- Body:
  - `id`: at most 64 characters
  - `type`: `"web_hook"`
  - `address`: HTTPS with a valid, not self-signed certificate
  - `token`: optional, at most 256 characters
  - `expiration`: Unix time in milliseconds
  - `params.ttl`: string, in seconds; default 604800
- Maximum channel lifetime: **not documented** (only the default; the server may cap it). There is no automatic renewal, so create a new channel with a new `id`.
- Stop: `POST https://www.googleapis.com/calendar/v3/channels/stop` with `id` and `resourceId`.
- Notifications have no body. Headers include `X-Goog-Channel-ID`, `X-Goog-Resource-ID`, and `X-Goog-Resource-State` (`sync`, `exists`, `not_exists`).
- Domain verification in the Cloud project is **no longer required** [DOMAIN].
- Implication: a device has no public HTTPS endpoint, so push needs a relay server (plus APNs to wake the app). Otherwise, poll with sync tokens.

## 9. Quotas, rate limits, and batching

[CAL/guides/quota]

- 10,000 requests per minute per project; 600 per minute per user per project; sliding window.
- Writing to one calendar in quick succession can trigger operational limits.
- Errors: 403 `userRateLimitExceeded` or `rateLimitExceeded`, or 429 `rateLimitExceeded`; 500 `backendError`. Use exponential backoff, with jitter [CAL/guides/errors].
- **Policy changes** [TIERS]: Standard and Scaled tiers launched 2026-11-24, with limits and billing enforced from 2027-04-01. Quota increases need the Scaled Tier (billing account; 1,000,000 free 2xx requests per day) or an internal-use exception. The 5,000 per day Standard cap is described for MCP servers. The quota page's introduction is worded loosely, so check in the console whether any daily cap applies to REST on the Standard Tier.
- From 2027-02-01, external AI agents must use MCP or `gwscli`. A human-operated calendar client is not one, but this matters if AI features are added.
- Batch [CAL/guides/batch]: at most 1000 calls, `multipart/mixed`, each call counts as a request, and execution order is not guaranteed. Path `/batch/calendar/v3` (derived from the documented `/batch/api_name/api_version` pattern).

## 10. Verification for a public app

[VERIFY, SENSITIVE, NOVER]

### Brand verification

- Public home page on a verified domain (not only a login page) that describes the app and links the privacy policy.
- Privacy policy on the same domain, at the same URL as on the consent screen, disclosing how Google user data is accessed, used, stored, and shared, and following Limited Use.
- Authorized domains verified in Search Console by a project Owner or Editor.
- In-app privacy notice.
- Google branding for the sign-in button.

### Sensitive scopes

- A justification per scope, including why narrower scopes would not work.
- A demo video showing the full OAuth grant flow, with the consent screen in English, the same app name and branding, and each scope in use.
- Request only scopes for features that are already implemented.
- Review can take up to 10 days.
- Remove non-production clients from the project before submitting.

### Restricted scopes and unverified apps

- No security assessment applies to Calendar scopes.
- Without verification, an External app in production works, with the warning screen, up to 100 users.

## Sources

| Key | URL |
| --- | --- |
| AUD | https://support.google.com/cloud/answer/15549945 |
| SETUP | https://support.google.com/cloud/answer/15544987 |
| NOVER | https://support.google.com/cloud/answer/13464323 |
| CLIENTS | https://support.google.com/cloud/answer/15549257 |
| VERIFY | https://support.google.com/cloud/answer/13464321 |
| RESTRICTED | https://support.google.com/cloud/answer/13464325 |
| DOMAIN | https://support.google.com/googleapi/answer/7072069 |
| OAUTH | https://developers.google.com/identity/protocols/oauth2 |
| NATIVE | https://developers.google.com/identity/protocols/oauth2/native-app |
| WEB | https://developers.google.com/identity/protocols/oauth2/web-server |
| POLICY | https://developers.google.com/identity/protocols/oauth2/policies |
| LOOPBACK | https://developers.google.com/identity/protocols/oauth2/resources/loopback-migration |
| SENSITIVE | https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification |
| GSI | https://developers.google.com/identity/sign-in/ios/start-integrating |
| TIERS | https://developers.google.com/workspace/guides/quota-usage-tiers |

`CAL` is `https://developers.google.com/workspace/calendar/api`:

- https://developers.google.com/workspace/calendar/api/auth
- https://developers.google.com/workspace/calendar/api/guides/sync
- https://developers.google.com/workspace/calendar/api/guides/version-resources
- https://developers.google.com/workspace/calendar/api/guides/recurringevents
- https://developers.google.com/workspace/calendar/api/guides/event-types
- https://developers.google.com/workspace/calendar/api/guides/calendar-status
- https://developers.google.com/workspace/calendar/api/guides/extended-properties
- https://developers.google.com/workspace/calendar/api/guides/push
- https://developers.google.com/workspace/calendar/api/guides/quota
- https://developers.google.com/workspace/calendar/api/guides/errors
- https://developers.google.com/workspace/calendar/api/guides/batch
- https://developers.google.com/workspace/calendar/api/v3/reference/events
- https://developers.google.com/workspace/calendar/api/v3/reference/events/list
- https://developers.google.com/workspace/calendar/api/v3/reference/events/patch
- https://developers.google.com/workspace/calendar/api/v3/reference/events/update
- https://developers.google.com/workspace/calendar/api/v3/reference/calendarList/list
- https://developers.google.com/workspace/calendar/api/v3/reference/acl/list
- https://developers.google.com/workspace/calendar/api/v3/reference/settings/list
- https://developers.google.com/workspace/calendar/release-notes
