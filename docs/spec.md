# Daze build spec

Dec 29, 2026 · @Cuz

## Scope and decisions

Daze is a native calendar for macOS and iPhone, with a Rust core and an end-to-end encrypted alert server on Railway. Windows comes later on the same core.

| Decision | Choice |
| --- | --- |
| Name | Daze under the icon, “Daze Calendar” on the App Store |
| Bundle ID | `dev.abdeen.calendar`, same for Mac and iPhone |
| Notification extension | `dev.abdeen.calendar.notifications` |
| Minimum OS | macOS 27 and iOS 27 |
| License | GPL-3.0-or-later, app and server |
| Calendars | Google, iCloud, local, link (ICS) |
| Google access | One External project, published; Google's verification before going public |
| Server | One hosted server; self-hosting is out of scope |
| Users | One for now, but every server table is keyed by account |

Analytics, ads and third-party crash reporting are out.

## Architecture

All calendar logic lives in Rust. Swift draws the UI and wraps the Apple-only APIs: EventKit, Keychain, notifications and background tasks.

Core and server share one Cargo workspace and the same request and response types. Swift sees one crate, `daze-ffi`.

| Job | Library |
| --- | --- |
| Swift bindings | `uniffi` |
| SQLite | `rusqlite`, bundled |
| HTTP | `reqwest` with `rustls` |
| Time zones | `jiff` |
| Recurrence | `rrule`, checked against Google’s own expansion |
| Encryption | `chacha20poly1305`, `hkdf`, `hpke`, `ed25519-dalek` |
| Server | `axum`, `sqlx`, Postgres |
| iCloud on Windows, later | `libdav` |

Rules that keep the core portable:

- `daze-ffi` exposes view-ready data and commands, never SQL rows or provider JSON.
- The core never touches the Keychain or EventKit directly. Swift passes them in as traits.
- Every provider implements one `CalendarProvider` trait and declares what it supports, so the UI hides what a calendar can’t do.

## Calendar sources and sync

Devices talk to Google and iCloud directly. The server never holds a calendar login.

| Source | Connection | How changes arrive | Writes |
| --- | --- | --- | --- |
| Google | Calendar API, OAuth with PKCE, token in Keychain | Change notice through the server, plus polling | Full |
| iCloud | EventKit, full access | `EKEventStoreChanged` | Events and calendars; no sharing |
| Local | SQLite | Immediate | Full |
| Link | HTTPS fetch of the ICS file | Hourly | None |

**Google**

- If Google reports a newer version, refetch and reapply only the fields the user changed. If the same field changed on both sides, ask.
- Support guests, RSVP, Meet links, colors, visibility, busy/free, attachments, focus time, out of office and working location ([event reference](https://developers.google.com/workspace/calendar/api/v3/reference/events)).
- Account-wide settings stay on the web: the API only offers get, list and watch for them ([API methods](https://developers.google.com/workspace/calendar/api/v3/reference)).

**iCloud**

- Treat EventKit as the source of truth and don’t mirror it into SQLite.
- Show only the iCloud account from EventKit, so Google calendars added in System Settings don’t appear twice.
- Don’t assume EventKit calendar IDs match between Mac and iPhone.

**Edits to repeating events** offer three choices: this event, this and following, or all events.

Offline edits go into an outbox and are sent in order once the device reconnects.

## Device database

Each device keeps one SQLite file. Tokens and keys stay in the Keychain, never in this file.

An edit in Daze never wipes a Google field Daze doesn’t show.

## Alerts

Alerts are set in Daze and sent by Daze. Google and iCloud only supply events.

### Rules

The most specific match wins:

1. The event’s own alerts
2. Conditional rules, highest priority first
3. The calendar’s default
4. The app default

A conditional rule either replaces the calendar default or adds to it. Conditions cover all-day, has guests, has a location, has a video link, RSVP status, event type, title text, duration and time of day.

Example: Meetings alerts at 10 and 5 minutes. Personal alerts at 1 hour. Any event with a location also alerts at 2 hours. All-day events alert at 9:00 the day before.

Google popup alerts sync both ways when Google can represent them. Google allows five custom reminders per event ([event reference](https://developers.google.com/workspace/calendar/api/v3/reference/events)); anything beyond that is stored only in Daze.

### Delivery

**Mac:** Daze runs as a login item and stays in the menu bar when its window closes. It sends its own alerts, so they work offline. Quitting it stops them.

**iPhone:**

1. A device syncs a calendar, applies the rules and works out every alert for the next 90 days.
2. It encrypts each alert’s text and uploads it with the send time.
3. The server checks for due alerts every second and pushes them through Apple.
4. The notification extension decrypts the text and shows it ([Apple’s guide](https://developer.apple.com/documentation/usernotifications/modifying-content-in-newly-delivered-notifications)).

If decryption fails, the notification reads “Upcoming event”. Pushes expire when the event ends, so a phone that was offline doesn’t get old alerts.

Snoozing creates a new one-off alert. Dismissing clears that alert on the user’s other devices.

An alert whose time had already passed when Daze first worked it out never fires, so adding an event, subscribing to a calendar or changing a rule doesn’t set off old alerts. Alerts that came due while Daze wasn’t running still fire.

### Keeping two devices consistent

- An alert’s ID is an HMAC of the event, occurrence and offset, so both devices produce the same ID and nothing sends twice.
- A device can only publish alerts for a calendar right after syncing it.
- Each calendar’s alert set has a revision number. The server rejects an upload based on an old one.

### Known gaps

- The server can’t read a new event, so a device has to process it first. If the Mac is asleep, iOS decides when the iPhone wakes. Apple doesn’t guarantee background pushes and advises no more than two or three an hour ([Apple’s guide](https://developer.apple.com/documentation/usernotifications/pushing-background-updates-to-your-app)).
- iCloud sends the server no change notice, so iCloud changes depend on the Mac running or iOS background refresh.
- An iPhone with no connection gets the alert when it reconnects.

## Encryption, pairing and recovery

The first device creates a random 256-bit account key. The server only ever stores that key encrypted.

| Key | Purpose | Where it lives |
| --- | --- | --- |
| Account key | Parent of the keys below | Keychain on each device |
| Alert key | Encrypts alert text | Keychain, shared with the notification extension |
| Record key | Encrypts rules, settings and local calendars | Derived when needed |
| ID key | Creates opaque alert and calendar IDs | Derived when needed |
| Device keys | Ed25519 for login, X25519 for receiving the account key | Private halves never leave the device |
| Recovery key | Decrypts a backup copy of the account key | Written down or saved by the user |

- Derive keys with HKDF-SHA256, one label per purpose. Encrypt with XChaCha20-Poly1305 and a random nonce.
- Authenticate the account ID, record ID and version with each ciphertext, so the server can’t swap or replay records unnoticed.
- Pad alert text to fixed sizes, because its length would otherwise hint at the title.
- Keep the alert key available after the first unlock. Otherwise alerts can’t be decrypted while the phone is locked.

### Pairing

The iPhone always does the scanning:

- **Adding a Mac:** the Mac shows its public key as a QR code. The iPhone scans it and sends the account key encrypted to that Mac.
- **Adding an iPhone:** the Mac shows a QR code with a one-time secret. The iPhone uses it to prove its public key is genuine, then the Mac sends the encrypted account key.

Pairing codes expire after five minutes and work once.

### Recovery and removal

- Setup shows the recovery key once and asks the user to confirm part of it.
- Losing every device and the recovery key means losing synced rules, settings and local calendars. Google and iCloud events are unaffected.
- Removing a device creates a new account key and re-encrypts everything stored.

### What the server can see

Alert times, number of alerts, device push tokens, IP addresses, record sizes and the calendar ID in Google’s change notices, which is often an email address. The server drops that ID on arrival and never logs it.

## Server

The server is one Rust binary plus Postgres on Railway. It has to stay running.

Creating an account needs an invite code until public release. A user can delete their account and everything the server stores for it.

**Sending alerts:** an alert shows once per device, even when two server instances overlap during a deploy or a send is retried. Temporary failures are retried until the alert expires.

**Google changes:** devices create the channels, because only they hold the Google login. The server passes each notice to the Mac at once and combines notices for the iPhone to stay within Apple’s guidance.

## Milestones

Each milestone ends with something usable every day.

1. **Mac, local and link calendars.** Month, week and day views, repeating events, alert rules and Mac alerts. Done when a weekly event with one moved occurrence survives a daylight saving change and alerts on time.
2. **Google.** Sign-in, two-way sync, calendar management and sharing. Done when a week of normal use needs no trip to Google’s site beyond the known web-only settings.
3. **iCloud on Mac.** Done when edits made in Daze and in Apple Calendar each show up in the other.
4. **Server and encrypted sync.** Accounts, pairing, recovery, encrypted records and Google change notices. Done when a database dump contains no readable event text or rule.
5. **iPhone.** All four calendar types plus pushed alerts. Done when an alert arrives with its real title on a locked phone that hasn’t opened Daze that day.
6. **Public release.** Publish the Google project, Google verification, App Store listing and open sign-up.
7. **Windows.** WinUI 3 interface, with iCloud through CalDAV.

Google verification needs a homepage and privacy policy on a verified domain, a demo video and a reason for each permission ([requirements](https://support.google.com/cloud/answer/13464321)). Before merging outside code, add an App Store exception to the license.

## To settle

- [ ] Does Google accept one iOS-type client for both the Mac and iPhone apps, with the hand-written sign-in? Its pages describe this only for Google's own library. Confirmed on the Mac; the iPhone app is still to be tried.
- [ ] Should local calendars sync between devices? This spec assumes yes, through the encrypted records.
- [ ] Which hostname should the server use?

## Research

Sonnet agents are strongly encouraged for research. Use them to search the web and find things out.

- Go after reputable sources. A page is not an authority just because a search returned it.
- Prefer well-established libraries with a reputation over a random GitHub project with 0 stars.
