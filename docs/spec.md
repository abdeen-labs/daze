# Daze spec

## Scope and decisions

Daze is a native calendar for macOS and iPhone, with a Rust core and an end-to-end encrypted alert server on Railway.

| Decision | Choice |
| --- | --- |
| Name | Daze under the icon, "Daze Calendar" on the App Store |
| Bundle ID | `dev.abdeen.calendar`, shared across macOS and iPhone. Debug builds use `dev.abdeen.calendar.debug` |
| Notification extension | `dev.abdeen.calendar.notifications` |
| Minimum OS | macOS 27 and iOS 27 |
| License | GPL-3.0-or-later, app and server |
| Calendars | Google, iCloud, local, link (ICS), and birthdays from Apple Contacts |
| Reminders | Apple Reminders via EventKit. Google Tasks is out of scope because its API does not support due times |
| Google access | Single External OAuth project |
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
| Recurrence | None: `daze-core/src/recur`, checked against RFC 5545 and Google's own expansion |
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
| Birthdays | EventKit, full access | `EKEventStoreChanged` | None |
| Local | SQLite | Immediate | Full |
| Link | HTTPS fetch of the ICS file | Hourly | None |
| Reminders | EventKit, full access to reminders | `EKEventStoreChanged` | Reminders; no subtasks, tags, flags, or images |

**Google**

- If Google reports a newer version, refetch and reapply only the fields the user modified. If the same field changed on both sides, prompt the user.
- Support guests, RSVP, Meet links, colors, visibility, busy/free, attachments, focus time, out of office, and working location ([event reference](https://developers.google.com/workspace/calendar/api/v3/reference/events)).
- Attachments are added as links and can be removed. There is no Drive picker or upload, because Daze does not request Drive access.
- Account-wide settings remain on the web: the API only supports get, list, and watch for them ([API methods](https://developers.google.com/workspace/calendar/api/v3/reference)).

**iCloud**

- Treat EventKit as the source of truth and do not mirror it into SQLite.
- Show only the iCloud account and the Birthdays calendar from EventKit so Google calendars added in System Settings do not appear twice.
- Do not assume EventKit calendar IDs match between macOS and iPhone.

**Birthdays**

- Read via EventKit calendar access without requiring Contacts permission, and available without an iCloud account.
- Read-only; birthdays are edited in Contacts. Hiding the calendar, turning off its alerts, and default alerts work as with other calendars, but per-event alerts are not supported.
- Each device generates birthday events locally with distinct EventKit identifiers. Daze matches them across devices by title minus the age suffix so alerts fire once; devices configured in different languages generate localized titles and may each alert.
- Appears alongside Google Calendar's birthday calendar if both are visible, duplicating shared entries.
- Birthdays from Contacts and from Google look the same: a gift in front of the title, which is shown as the source wrote it, and a card without the kind, repeat rule, and free time that every birthday has. Google gives anniversaries and other dates the same event type; they are shown as ordinary events.

**Reminders**

- Reminders are separate from events. Daze does not store or sync reminder content; iCloud synchronizes them across devices.
- Lists from all EventKit accounts are shown. List visibility, the default list, and whether completed reminders are shown are per-device settings.
- A date-only reminder is never converted between time zones. A timed reminder may specify a time zone or float.
- Overdue reminders are also displayed on today.
- Completing a repeating reminder advances it to its next due date; only the current instance is shown.
- The OS delivers reminder notifications. Daze maintains an alarm at the due time, updates it when the due time changes, and preserves all other alarms.
- Links added in Apple Reminders are not readable through EventKit, and Apple Reminders does not display links added by Daze.

**Edits to repeating events** offer three scopes: this event, this and following, or all events.

Offline edits queue in an outbox and are replayed in order once the device reconnects.

## Moving events and merging calendars

An event can move to any calendar that accepts events. Within iCloud, or within one Google account, the event itself moves. Between services or accounts, Daze creates it again and then deletes the original.

- The original is deleted only once the new event is safe, which for Google means that Google has accepted it. Until then the original is hidden. If the new event is discarded, the original shows again.
- A series moves with its edited and deleted occurrences, as a whole or from one occurrence on. A single occurrence can't change calendars.
- Guests of an event the user organizes are invited again if the new calendar supports guests. An event someone else organizes becomes a private copy without guests.
- The editor says what will change before saving. A meeting link goes into the URL or notes when the new calendar has no video calls, and attachment links go into the notes.
- iCloud accepts a series only if one rule describes it, because EventKit can't add extra dates. Occurrences that iCloud changed on their own are read up to 12 years ahead.

Merging a calendar moves all its events to another one and then deletes it. It is offered for calendars the user may delete for good, as an alternative to deleting them with their events.

- A merge continues in the background, survives quitting, and waits for a connection if it needs one.
- The calendar is deleted only after a look at all of it finds nothing left to move. For Google this look follows a sync.
- Events with other people don't move between services or accounts, because each would send a cancellation or decline an invitation. If any stay behind, or an event is refused, the calendar is kept and Daze says why.
- Mirroring from the calendar into the one it merges into ends, and its copies are deleted.
- Moved events without alerts of their own follow the new calendar's default alerts.

## Mirroring

A mirroring rule performs one-way replication of events from a source calendar to a destination calendar so busy time from one calendar appears on another.

- Any calendar except Birthdays can be a source. Local and writable Google calendars can be destinations. iCloud calendars cannot be destinations because EventKit lacks a reliable metadata marker and does not report sync completion.
- At most one rule may exist per ordered calendar pair, and a rule's source and destination cannot be changed after creation. Each rule covers the past 2 weeks and 1 to 52 weeks ahead (default: 8 weeks); older copies are preserved as history.
- Copies default to the title "Busy" unless configured otherwise in the rule. Location and notes are optional. Guests, call links, attachments, and colors are never copied; declined and canceled events are skipped.
- Recurring series are copied as series. Event times are copied as wall-clock time plus time zone.
- Copies never trigger alerts, are never re-mirrored, are read-only in Daze, and are hidden while their source calendar is visible unless the user enables showing copies.
- Each copy's ID is derived from the rule's random ID and authenticated with an HMAC, ensuring deterministic IDs across devices, preventing forgery, and revealing no source metadata.
- A rule executes only when both calendars are present, authorized, and recently refreshed. Otherwise it pauses, reports the reason, and deletes nothing.
- Rules sync between devices as encrypted records. A synced rule with an iCloud source remains paused until the user confirms the matching calendar on the local device.
- Disabling a rule leaves existing copies intact. Deleting a rule either deletes its copies or converts them into ordinary events.

## Video calls

Daze extracts join links from an event's location, URL, or notes, identifies the service, and opens the call in the native app if installed or in the browser otherwise. Google's structured conference data takes precedence over links parsed from text. Links to whiteboards, documents, and chat servers are treated only as regular location or URL links.

- Join is offered on the event card, in menus and the menu bar, in event lists from 10 minutes before the start until the end, and on alerts.
- Pushed alerts include the link in their encrypted payload only when it fits within existing padding, so ciphertext size does not reveal whether an event has a call. When the link does not fit, Join is offered only if the alert's location contains a recognized link.
- Native app links are constructed only from recognized join URLs using an allowlisted set of schemes, since event text is untrusted input.
- Whether calls open in native apps is a per-device setting.

## Device database

Each device maintains one SQLite file. Tokens and keys stay in the Keychain, never in SQLite. On the Mac, release builds use the data protection keychain, where items can't be restored to another Mac and only apps signed by the same team for Daze's access groups can read them. Debug builds use the login keychain instead, so the two never share items.

An edit in Daze must never overwrite or clear a Google field that Daze does not display.

## Alerts

Alerts are configured and delivered by Daze. Google and iCloud only supply events.

### Rules

The most specific match wins:

1. The event's own alerts
2. Conditional rules, highest priority first
3. The calendar's default
4. The app default

Turning off a calendar's alerts silences all of these and its snoozed alerts, on every device. The settings are kept for when they are turned on again. Hiding a calendar does not silence it.

A conditional rule either replaces or adds to the calendar default. Conditions cover all-day, has guests, has a location, has a video link, RSVP status, event type, title text, duration, and time of day.

Example: Meetings alert at 10 and 5 minutes. Personal alerts at 1 hour. Any event with a location also alerts at 2 hours. All-day events alert at 9:00 the day before.

Google popup alerts sync bidirectionally when Google can represent them. Google allows up to five custom reminders per event ([event reference](https://developers.google.com/workspace/calendar/api/v3/reference/events)); any beyond that are stored only in Daze.

### Delivery

**Mac:** Daze runs as a login item and keeps running when its window closes. It delivers its own alerts locally so they work offline. Quitting the app stops alerts.

**iPhone:**

1. A device syncs a calendar, evaluates alert rules, and computes every alert for the next 60 days. The server accepts up to 90 days, plus one day for clock skew.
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
- iCloud sends no server change notifications, so iCloud updates depend on the Mac running or iOS background refresh. On iPhone, Daze requests a background refresh at least 15 minutes after the previous run; iOS schedules execution at its discretion (typically later) and withholds runs when Background App Refresh is disabled or the app was force-quit. Each refresh publishes only iCloud changes already synced by iOS; subsequent changes wait for the next run.
- An offline iPhone receives pending alerts once it reconnects (if the event has not ended).

## Menu bar

On macOS, a menu bar item displays an icon, the day number, both, or a short date, and optionally the next event with time remaining. Disabling the menu bar item does not affect alert delivery.

- The next-event indicator skips all-day, declined, canceled, and free events. Event titles are truncated and can be hidden.
- From 10 minutes before an event with a call until it ends, the menu bar item displays a video icon and the popover offers Join.
- The popover lists 1, 2, 3, or 7 days. Individual calendars can be excluded; newly added calendars are included by default.
- The popover also lists overdue and due-today reminders unless disabled.
- Menu bar settings are stored per device.

## Assistants

On macOS, Daze can expose calendars to AI assistants via the Model Context Protocol (MCP). It is disabled by default, and no socket listens while disabled.

- The server runs in-process and listens on `127.0.0.1` only. Clients launch the `daze-mcp` helper bundled inside `Daze.app`, which connects to Daze and launches it in the background if needed.
- Each assistant has its own Keychain-stored key that can be revoked individually. Both sides perform mutual challenge-response authentication (app first) without transmitting the key.
- Each assistant is granted either read-only or read-write access, enforced on every tool call.
- The user controls which calendars are exposed; new calendars are visible by default. While a hidden iCloud calendar is missing, unrecognized iCloud calendars remain hidden until the user decides.
- Assistants access only explicitly enabled reminder lists and can list, search, add, and complete reminders in them. New lists, or lists returning under a new ID, remain hidden by default.
- Guests are emailed only when explicitly requested by the tool call. Because iCloud always notifies guests on updates, edits that would notify guests are rejected unless emailing guests is requested.
- Daze retains the last 50 requests locally (timestamp, assistant, tool, and outcome—never event content). Assistant configuration and logs do not sync.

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

### Device list

- Every change to the device list is signed by a device in it and chained to the previous one by hash. Each device remembers the last state it verified, so the server can neither add a device nor roll the list back or alter it.
- A device that joins treats every device already in the list as known, and so does the device that lets it in. The other devices point it out as new until the user acknowledges it there.
- A device that can no longer sync with the account says so in one way, whether it was removed, the account was deleted, it missed too much, or the server's device list doesn't verify. It syncs nothing in that state. The way out is to sign out and join again, and it ends by itself if a good device list arrives.

### Recovery key

- Setup displays the recovery key once with a copy button and does not require a verification quiz.
- Losing all devices and the recovery key permanently loses synced rules, settings, and local calendars. Google and iCloud events are unaffected.
- A new recovery key makes the previous one useless.
- If someone logs in with the recovery key but doesn't appear in the device list within five minutes, Daze warns that it was used. Replacing the recovery key then also changes the account key and locks that device out.

### Removing a device and signing out

- Removing a device locks it out at the server, changes the account key, and re-encrypts all stored records. If this is interrupted after the lockout, it finishes with the next sync.
- Removal requires a new recovery key only if the removed device joined with the present one or set it, or if someone outside the list has used it. Daze doesn't trace which devices a stolen, unlocked device may have added; they appear as new on the other devices, and the user can remove them.
- A device that signs out disappears from the list. The other devices change the account key by themselves, without asking or telling anyone, unless there is a warning about the recovery key to settle first.
- Signing out needs a connection while the device is still in the account. Local calendars, rules, and settings stay on the device.

### Server visibility

The server can observe alert timestamps, alert counts, device push tokens, IP addresses, record sizes, and the calendar ID in Google change notices (often an email address). The server drops that calendar ID on arrival and never logs it.

## Server

The server is a single Rust binary backed by Postgres on Railway and runs continuously.

Account creation requires an invite code until public release. Users can delete their account and all associated server data.

**Alert delivery:** Each alert is delivered once per device, even when two server instances overlap during a deploy or a delivery is retried. Transient failures retry until the alert expires.

**Google changes:** Devices create watch channels because only devices hold Google credentials. The server forwards each notice to macOS immediately and coalesces notices for iPhone to stay within Apple's background push guidelines.

## Planned

- **Public release.** Publish the Google project, complete Google verification, publish the App Store listing, and open sign-up. Google verification requires a homepage and privacy policy on a verified domain, a demo video, and justification for each scope ([requirements](https://support.google.com/cloud/answer/13464321)).
- **Windows.** WinUI 3 interface on the same core, with iCloud via CalDAV.
