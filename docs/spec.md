# Daze build spec

Dec 29, 2026 · @Cuz

## Scope and decisions

Daze is a native calendar for macOS and iPhone, with a Rust core and an end-to-end encrypted alert server on Railway. Windows support will follow on the same core.

| Decision | Choice |
| --- | --- |
| Name | Daze under the icon, "Daze Calendar" on the App Store |
| Bundle ID | `dev.abdeen.calendar`, shared across macOS and iPhone. Debug builds use `dev.abdeen.calendar.debug` |
| Notification extension | `dev.abdeen.calendar.notifications` |
| Minimum OS | macOS 27 and iOS 27 |
| License | GPL-3.0-or-later, app and server |
| Calendars | Google, iCloud, local, link (ICS) |
| Reminders | Apple Reminders through EventKit. Google Tasks is out of scope because its API can't read or write a due time |
| Google access | Single External OAuth project, published; requires Google verification before public release |
| Server | Single hosted server; self-hosting is out of scope |
| Users | Single user initially, with all server tables keyed by account |

No analytics, ads, or third-party crash reporting.

## Architecture

All calendar logic lives in Rust. Swift renders the UI and wraps Apple-only APIs: EventKit, Keychain, notifications, and background tasks.

Core and server share a Cargo workspace and the same request/response types. Swift interfaces with a single crate, `daze-ffi`.

| Responsibility | Library |
| --- | --- |
| Swift bindings | `uniffi` |
| SQLite | `rusqlite`, bundled |
| HTTP | `reqwest` with `rustls` |
| Time zones | `jiff` |
| Recurrence | `rrule`, validated against Google's own expansion |
| Encryption | `chacha20poly1305`, `hkdf`, `hpke`, `ed25519-dalek` |
| Server | `axum`, `sqlx`, Postgres |
| Assistants (MCP) | `rmcp` |
| iCloud on Windows (planned) | `libdav` |

Portability rules:

- `daze-ffi` exposes view-ready data and commands, never SQL rows or provider JSON.
- The core never accesses Keychain or EventKit directly; Swift injects them through traits.
- Every provider implements the `CalendarProvider` trait and declares its supported capabilities so the UI hides unsupported features.

## Calendar sources and sync

Devices communicate with Google and iCloud directly. The server never holds calendar credentials.

| Source | Connection | How changes arrive | Writes |
| --- | --- | --- | --- |
| Google | Calendar API, OAuth with PKCE, token in Keychain | Change notices via the server, plus polling | Full |
| iCloud | EventKit, full access | `EKEventStoreChanged` | Events and calendars; no sharing |
| Local | SQLite | Immediate | Full |
| Link | HTTPS fetch of the ICS file | Hourly | None |
| Reminders | EventKit, full access to reminders | `EKEventStoreChanged` | Reminders; no subtasks, tags, flags, or images |

**Google**

- If Google reports a newer version, refetch and reapply only the fields the user modified. If the same field changed on both sides, prompt the user.
- Support guests, RSVP, Meet links, colors, visibility, busy/free, attachments, focus time, out of office, and working location ([event reference](https://developers.google.com/workspace/calendar/api/v3/reference/events)).
- Account-wide settings remain on the web: the API only supports get, list, and watch for them ([API methods](https://developers.google.com/workspace/calendar/api/v3/reference)).

**iCloud**

- Treat EventKit as the source of truth and do not mirror it into SQLite.
- Show only the iCloud account from EventKit so Google calendars added in System Settings do not appear twice.
- Do not assume EventKit calendar IDs match between macOS and iPhone.

**Reminders**

- Reminders are separate from events. Daze stores and syncs none of their content; iCloud keeps them in step across devices.
- Lists from every account in EventKit are shown. Visibility, the default list, and showing completed reminders are per-device settings.
- A reminder without a time is a date and is never converted between time zones. One with a time may have a time zone or float.
- Overdue reminders are also shown on today.
- Completing a repeating reminder advances it to its next date. Only the current instance is shown.
- The system sends reminder notifications. Daze keeps an alarm at the due time, moves it with the due time, and leaves other alarms alone.
- Links added in the Reminders app are not readable through EventKit, and the Reminders app doesn't show links added by Daze.

**Edits to repeating events** offer three scopes: this event, this and following, or all events.

Offline edits queue in an outbox and are replayed in order once the device reconnects.

## Mirroring

A mirroring rule copies events one way from a source calendar to a destination calendar and keeps the copies up to date, so that time taken in one shows as busy in the other.

- Any calendar can be a source. Local and writable Google calendars can be destinations. iCloud calendars cannot: EventKit has no reliable place for a mark and does not report when a sync has finished.
- There is one rule per pair of calendars, and a rule's calendars cannot change. It covers the past 2 weeks and 1 to 52 weeks ahead (8 by default). Older copies stay as history.
- Copies are titled "Busy" unless the rule says otherwise. Location and notes are optional. Guests, call links, attachments, and colors are never copied, and declined and canceled events are skipped.
- Series are copied as series. Times are copied as wall-clock time plus a time zone.
- Copies never alert, are never mirrored onward, cannot be edited in Daze, and are hidden while their source calendar is visible unless the user chooses to show them.
- Every copy's ID is derived from the rule's random ID and sealed with an HMAC, so all devices make the same copy, nobody else can forge one, and it reveals nothing about the source.
- A rule runs only if both calendars are present, permitted, and recently refreshed. Otherwise it waits and shows why, and deletes nothing.
- Rules sync between devices as encrypted records. A rule from another device with an iCloud source waits until the user confirms the calendar on this device.
- Turning a rule off leaves its copies. Deleting it either deletes them or keeps them as ordinary events.

## Video calls

Daze finds the join link in an event's location, URL, or notes, names the service, and opens the call in the service's app when it is installed, otherwise in the browser. Google's own conference data takes precedence over links found in text. Links to boards, notes, and chat servers count only as an event's location or URL.

- Join is offered on the event card, in menus and the menu bar, in lists from 10 minutes before the start until the end, and on alerts.
- Pushed alerts carry the link in their encrypted payload, but only where there would otherwise be padding, so an alert's size does not reveal which events have calls. An alert with no room for the link offers Join only if its location contains one.
- App links are built only from a recognized link, with a fixed list of schemes, because event text can come from anyone.
- Whether calls open in their app is set per device.

## Device database

Each device maintains one SQLite file. Tokens and keys stay in the Keychain, never in SQLite.

An edit in Daze must never overwrite or clear a Google field that Daze does not display.

## Alerts

Alerts are configured and delivered by Daze. Google and iCloud only supply events.

### Rules

The most specific match wins:

1. The event's own alerts
2. Conditional rules, highest priority first
3. The calendar's default
4. The app default

A conditional rule either replaces or adds to the calendar default. Conditions cover all-day, has guests, has a location, has a video link, RSVP status, event type, title text, duration, and time of day.

Example: Meetings alert at 10 and 5 minutes. Personal alerts at 1 hour. Any event with a location also alerts at 2 hours. All-day events alert at 9:00 the day before.

Google popup alerts sync bidirectionally when Google can represent them. Google allows up to five custom reminders per event ([event reference](https://developers.google.com/workspace/calendar/api/v3/reference/events)); any beyond that are stored only in Daze.

### Delivery

**Mac:** Daze runs as a login item and keeps running when its window closes. It delivers its own alerts locally so they work offline. Quitting the app stops alerts.

**iPhone:**

1. A device syncs a calendar, evaluates alert rules, and computes every alert for the next 90 days.
2. It encrypts each alert's payload and uploads it with the trigger timestamp.
3. The server checks for due alerts every second and pushes them via APNs.
4. The notification extension decrypts the payload and displays it ([Apple's guide](https://developer.apple.com/documentation/usernotifications/modifying-content-in-newly-delivered-notifications)).

If decryption fails, the notification displays "Upcoming event". Pushes expire when the event ends so an offline phone does not receive stale alerts upon reconnecting.

Snoozing creates a new one-off alert. Dismissing clears that alert across the user's other devices.

An alert whose trigger time had already passed when Daze first computed it never fires, preventing old alerts from firing when adding an event, subscribing to a calendar, or changing a rule. Alerts that came due while Daze was not running still fire.

### Multi-device consistency

- An alert ID is an HMAC of the event, occurrence, and offset, so all devices derive the same ID and alerts are never sent twice.
- A device may publish alerts for a calendar only immediately after syncing it.
- Each calendar's alert set carries a revision number; the server rejects uploads based on an outdated revision.

### Known limitations

- The server cannot read new events, so a device must process them first. If the Mac is asleep, iOS controls when the iPhone wakes. Apple does not guarantee background push delivery and recommends no more than two or three per hour ([Apple's guide](https://developer.apple.com/documentation/usernotifications/pushing-background-updates-to-your-app)).
- iCloud sends no server change notifications, so iCloud updates depend on the Mac running or iOS background refresh.
- An offline iPhone receives pending alerts once it reconnects (if the event has not ended).

## Menu bar

On the Mac, a menu bar item shows an icon, the day, both, or a short date, and optionally the next event with the time left. It can be turned off; alerts keep working without it.

- The next event skips all-day, declined, canceled, and free events. Its title is shortened and can be hidden.
- From 10 minutes before an event with a call until it ends, the item shows a video icon and the panel offers Join.
- The panel lists 1, 2, 3, or 7 days. Calendars can be left out of it; new ones are included.
- The panel also lists reminders that are overdue or due today, unless that is turned off.
- These settings stay on the Mac.

## Assistants

On the Mac, Daze can offer its calendars to assistants through the Model Context Protocol. It is off by default, and nothing listens while it is off.

- The server runs inside the app and listens on 127.0.0.1 only. Clients start the `daze-mcp` helper inside Daze.app, which connects to the app and starts it in the background if needed.
- Each assistant has its own key, stored in the Keychain and revocable on its own. Both sides prove they know it, the app first, and it is never sent.
- An assistant can view, or view and edit. The app checks this on every call.
- The user chooses which calendars assistants see. New calendars are visible by default. While a hidden iCloud calendar is missing, unrecognized iCloud calendars stay hidden until the user decides.
- Assistants see only the reminder lists the user turns on, and can list, search, add, and complete reminders in them. A new list, or one that returns under a new ID, stays hidden.
- Guests are emailed only when the call asks for it. iCloud always tells guests, so a change that would reach them is refused without that.
- Daze keeps the last 50 requests on the device: time, assistant, tool, and outcome, never event content. Nothing about assistants syncs.

## Encryption, pairing, and recovery

The first device generates a random 256-bit account key. The server only ever stores that key encrypted.

| Key | Purpose | Storage |
| --- | --- | --- |
| Account key | Root key for the derived keys below | Keychain on each device |
| Alert key | Encrypts alert payloads | Keychain, shared with the notification extension |
| Record key | Encrypts rules, settings, and local calendars | Derived on demand |
| ID key | Derives opaque alert and calendar IDs | Derived on demand |
| Device keys | Ed25519 for authentication, X25519 for receiving the account key | Private halves never leave the device |
| Recovery key | Decrypts a backup copy of the account key | Saved by the user |

- Derive subkeys with HKDF-SHA256 using one label per purpose. Encrypt with XChaCha20-Poly1305 and a random nonce.
- Authenticate the account ID, record ID, and version as associated data with each ciphertext so the server cannot swap or replay records undetected.
- Pad alert payloads to fixed sizes so ciphertext length does not leak event titles.
- Store the alert key with `AfterFirstUnlock` accessibility so alerts can be decrypted while the phone is locked.

### Pairing

The iPhone always scans the QR code:

- **Adding a Mac:** The Mac displays its public key as a QR code. The iPhone scans it and sends the account key encrypted to that Mac.
- **Adding an iPhone:** The Mac displays a QR code containing a one-time secret. The iPhone uses it to authenticate its public key, and the Mac sends the encrypted account key.

Pairing codes expire after five minutes and are single-use.

### Recovery and removal

- Setup displays the recovery key once, with a button to copy it, and never tests the user on it.
- Losing all devices and the recovery key permanently loses synced rules, settings, and local calendars. Google and iCloud events are unaffected.
- Removing a device rotates the account key and re-encrypts all stored records.

### Server visibility

The server can observe alert timestamps, alert counts, device push tokens, IP addresses, record sizes, and the calendar ID in Google change notices (often an email address). The server drops that calendar ID on arrival and never logs it.

## Server

The server is a single Rust binary backed by Postgres on Railway and runs continuously.

Account creation requires an invite code until public release. Users can delete their account and all associated server data.

**Alert delivery:** Each alert is delivered once per device, even when two server instances overlap during a deploy or a delivery is retried. Transient failures retry until the alert expires.

**Google changes:** Devices create watch channels because only devices hold Google credentials. The server forwards each notice to macOS immediately and coalesces notices for iPhone to stay within Apple's background push guidelines.

## Milestones

Each milestone produces a daily-usable build.

1. **Mac, local, and link calendars.** Month, week, and day views, repeating events, alert rules, and macOS alerts. Done when a weekly event with one moved occurrence survives a daylight saving transition and alerts on time.
2. **Google.** Sign-in, two-way sync, calendar management, and sharing. Done when a week of normal use requires no visit to Google Calendar on the web beyond known web-only settings.
3. **iCloud on Mac.** Done when edits made in Daze and Apple Calendar appear in each other.
4. **Server and encrypted sync.** Accounts, pairing, recovery, encrypted records, and Google change notices. Done when a database dump contains no readable event text or rules.
5. **iPhone.** All four calendar types plus pushed alerts. Done when an alert arrives with its real title on a locked phone that has not opened Daze that day.
6. **Public release.** Publish the Google project, complete Google verification, publish the App Store listing, and open sign-up.
7. **Windows.** WinUI 3 interface, with iCloud via CalDAV.

Google verification requires a homepage and privacy policy on a verified domain, a demo video, and justification for each scope ([requirements](https://support.google.com/cloud/answer/13464321)). Before merging external contributions, add an App Store exception to the license.

## Open questions

- [ ] Does Google accept a single iOS-type OAuth client for both the macOS and iPhone apps using a custom sign-in flow? Google's documentation only covers this for its own SDK. Confirmed on macOS; not yet tested on iPhone.
- [ ] Should local calendars sync between devices? This spec assumes yes, via encrypted records.
- [ ] Which hostname should the server use?
