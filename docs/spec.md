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
| Recurrence | Custom (`daze-core/src/recur`), validated against RFC 5545 and Google's own expansion |
| Encryption | `chacha20poly1305`, `hkdf`, `hpke`, `ed25519-dalek` |
| Server | `axum`, `sqlx`, Postgres |
| Assistants (MCP) | `rmcp` |
| Mac updates | Sparkle |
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
- Read-only; birthdays are edited in Contacts. Hiding the calendar, disabling its alerts, and configuring default alerts work as with other calendars, but per-event alerts are not supported.
- Each device generates birthday events locally with distinct EventKit identifiers. Daze matches them across devices by title minus the age suffix so alerts fire once; devices configured in different languages generate localized titles and may each alert.
- Appears alongside Google Calendar's birthday calendar if both are visible, duplicating shared entries.
- Birthdays from Contacts and Google render identically: a gift icon precedes the unmodified title from the source, and the detail card omits fields common to all birthdays (event type, recurrence rule, and free-time status). Google assigns the birthday event type to anniversaries and other special dates as well; those render as ordinary events.

**Reminders**

- Reminders are separate from events. Daze does not store or sync reminder content; iCloud synchronizes them across devices.
- Lists from all EventKit accounts are shown. List visibility, the default list, and whether completed reminders are shown are per-device settings.
- A date-only reminder is never converted between time zones. A timed reminder may specify a time zone or float.
- Overdue reminders are also displayed on today.
- Completing a repeating reminder advances it to its next due date; only the current instance is shown.
- The OS delivers reminder notifications. Daze maintains an alarm at the due time, updates it when the due time changes, and preserves all other alarms.
- Links added in Apple Reminders are not readable through EventKit, and Apple Reminders does not display links added by Daze.

**Edits to repeating events** offer three scopes: this event, this and following, or all events.

**Guest notifications:**

- Saving, moving, or deleting an event sends no email unless the user chooses to notify recipients. When a change affects guests or an organizer, Daze prompts first (after the scope prompt for a repeating event). Changes that are not shared with others, such as alerts, do not prompt.
- On Google, guests who use Google Calendar see changes even without an email. iCloud always notifies attendees with no option to suppress email, so Daze warns the user and offers only to continue or cancel.
- Replying to an invitation always notifies the organizer.
- On Google, changes to someone else's invitation apply only to the user's calendar unless the organizer allows guests to modify the event. An update from the organizer can overwrite those changes, and the editor displays a note to that effect.
- **Copy without guests** creates an independent event owned by the user from a single occurrence or an entire series in the same calendar. For an invitation, the copy can be kept alongside the invitation or replace it. Replacing the invitation deletes and declines it: without emailing the organizer on Google, while iCloud notifies the organizer.

Offline edits queue in an outbox and are replayed in order once the device reconnects.

## Moving events and merging calendars

An event can be moved to any writable calendar. Within iCloud or within a single Google account, the event moves in place. Across services or accounts, Daze recreates the event on the destination calendar and deletes the original.

- The original event is deleted only after the replacement is durably saved (for Google, once the API accepts the write). Until then, the original is hidden; if the replacement is discarded, the original is restored.
- A recurring series moves with its modified and deleted occurrences, either as a whole or starting from a chosen occurrence. A single occurrence cannot move to another calendar.
- When moving an event organized by the user, guests are re-invited if the destination calendar supports guests. Events organized by others become private copies without guests.
- The editor previews any field changes before saving. If the destination calendar does not support video calls, the meeting link moves to the URL or notes; attachment links move to the notes.
- iCloud accepts a recurring series only when expressible as a single recurrence rule, because EventKit does not support extra dates. Individually modified iCloud occurrences are read up to 12 years ahead.

Merging a calendar moves all its events to a destination calendar and then deletes the source calendar. It is offered for permanently deletable calendars as an alternative to deleting the calendar and its events.

- A merge runs in the background, persists across app restarts, and waits for connectivity when required.
- The source calendar is deleted only after a full scan confirms no events remain to move (for Google, following a sync).
- Events with guests do not move across services or accounts because doing so would send cancellations or decline invitations. If any events remain unmoved or are rejected by the destination, the source calendar is kept and Daze reports the reason.
- Any mirroring rule from the source calendar to the destination calendar is removed along with its copies.
- Moved events without per-event alerts inherit the destination calendar's default alerts.

## Mirroring

A mirroring rule performs one-way replication of events from a source calendar to a destination calendar so busy time from one calendar appears on another.

- Any calendar except Birthdays can be a source. Local and writable Google calendars can be destinations. iCloud calendars cannot be destinations because EventKit lacks a reliable metadata marker and does not report sync completion.
- At most one rule may exist per ordered calendar pair, and a rule's source and destination cannot be changed after creation. Each rule covers the past 2 weeks and 1 to 52 weeks ahead (default: 8 weeks); older copies are preserved as history.
- Copies default to the title "Busy" unless configured otherwise in the rule. Location and notes are optional. Guests, call links, attachments, and colors are never copied; declined and canceled events are skipped.
- Recurring series are copied as series. Event times are copied as wall-clock time plus time zone.
- Copies never trigger alerts, are never re-mirrored, are read-only in Daze, and are hidden while their source calendar is visible unless the user enables showing copies.
- Each copy's ID is derived from the rule's random ID and authenticated with an HMAC, ensuring deterministic IDs across devices and preventing forgery. The copy also stores a hash of the source event ID; a reader with access to the destination calendar who already knows the source event ID (such as another guest) can correlate the copy with the source event.
- A rule executes only when both calendars are present, authorized, and recently refreshed. Otherwise it pauses, reports the reason, and deletes nothing.
- Each rule has a sync toggle, enabled by default. Synced rules are stored as encrypted records and run automatically on all devices without prompting; for iCloud sources, each device resolves the calendar by name on initial binding and tracks it across subsequent renames. Disabling sync removes the rule from other devices while keeping it active locally and leaving existing copies intact.
- Separate rules targeting the same calendars on different devices copy each event only once. The first copy created serves both rules and retains its originating rule's options; if that rule stops updating it, the other rule takes over after 10 minutes (60 minutes for an iCloud source). On Google calendars, deduplication is scoped to copies created by the same Google account so collaborators sharing a calendar do not interfere with each other's copies.
- Disabling a rule leaves existing copies intact. Deleting a rule either deletes its copies or converts them into ordinary events.

## Video calls

Daze extracts join links from an event's location, URL, or notes, identifies the service, and opens the call in the native app if installed or in the browser otherwise. Google's structured conference data takes precedence over links parsed from text. Links to whiteboards, documents, and chat servers are treated only as regular location or URL links.

- Join is offered on the event card, in menus and the menu bar, in event lists from 10 minutes before the start until the end, and on alerts.
- Pushed alerts include the link in their encrypted payload only when it fits within existing padding, so ciphertext size does not reveal whether an event has a call. When the link does not fit, Join is offered only if the alert's location contains a recognized link.
- Native app links are constructed only from recognized join URLs using an allowlisted set of schemes, since event text is untrusted input.
- Whether calls open in native apps is a per-device setting.

## Device database

Each device maintains one SQLite file. Tokens and keys stay in the Keychain, never in SQLite. On macOS, release builds use the data protection keychain, where items cannot be restored to another Mac and only apps signed by the same team for Daze's access groups can read them. Debug builds use the login keychain instead, so the two never share items.

An edit in Daze must never overwrite or clear a Google field that Daze does not display.

## Alerts

Alerts are configured and delivered by Daze. Google and iCloud only supply events.

### Rules

The most specific match wins:

1. The event's own alerts
2. Conditional rules, highest priority first
3. The calendar's default
4. The app default

Disabling a calendar's alerts silences all of these levels as well as its snoozed alerts across every device while preserving the underlying alert settings for when alerts are re-enabled. Hiding a calendar does not silence it.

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

## Updates

On macOS, Daze checks for and installs updates from a signed Sparkle feed. See [`releasing.md`](releasing.md) for feed configuration and release procedures.

- Daze checks daily unless disabled in Settings, and on demand via Check for updates. Update checks transmit only the installed app version.
- Available updates appear in the main window and the menu bar popover. Nothing downloads until the user selects Update.
- After downloading, the user chooses when to relaunch. A staged update that has not been relaunched installs on quit.
- Dismissing an update hides that version until Daze restarts or the user manually checks again; newer versions are still surfaced.
- Builds without a configured update feed never perform checks and hide all update controls.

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

- Every device-list update is signed by an existing member device and hash-chained to the previous entry. Each device stores its last verified state, preventing the server from adding devices, rolling back history, or tampering with the list.
- Settings > Sync lists all devices along with when and how each was added. Adding a device does not notify other devices.
- A device that can no longer sync with the account presents a single generic signed-out state regardless of cause—whether it was removed, the account was deleted, its history fell too far behind, or the server's device list failed verification. Sync halts in this state. Recovery requires signing out and rejoining, unless a valid device list subsequently arrives, which clears the state automatically.

### Recovery key

- Setup displays the recovery key once with a copy button and does not require a verification quiz.
- Losing all devices and the recovery key permanently loses synced rules, settings, and local calendars. Google and iCloud events are unaffected.
- Generating a new recovery key invalidates the previous one.
- If an unknown login uses the recovery key without appearing in the device list within five minutes, Daze warns that the recovery key was used. Replacing the recovery key then also rotates the account key and locks out that device.

### Removing a device and signing out

- Removing a device revokes its server access, rotates the account key, and re-encrypts all stored records. If interrupted after revocation, rotation completes on the next sync.
- Removal requires generating a new recovery key only if the removed device joined with or created the current recovery key, or if an unlisted device has used it. Daze does not track which devices a stolen, unlocked device may have paired; Settings > Sync lists any such devices so the user can remove them.
- When a device signs out, it is removed from the device list. Remaining devices rotate the account key automatically without prompting or notifying the user, unless an unresolved recovery-key warning must be addressed first.
- Signing out requires network connectivity while the device is still in the account. Local calendars, rules, and settings remain on the device.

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
