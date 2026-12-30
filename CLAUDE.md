# Daze

A native calendar for macOS and iPhone with a Rust core and an end-to-end encrypted alert
server. The build spec is `docs/spec.md`; read it before changing behavior. Research briefs
with library versions, API facts and known pitfalls are in `docs/research/`.

## Layout
- `crates/daze-core`: all calendar logic. `src/model` is the shared vocabulary; change it
  deliberately, because every other module and the Swift app depend on it. `src/engine` is
  the facade everything goes through, `src/provider` holds the calendar sources and says how
  a new one fits, and `src/platform.rs` has the traits the app implements.
- `crates/daze-core/src/google`: the Google source: sign-in, sync, the outbox and conflict
  handling. Its tests in `tests/google` run against the stand-in in `tests/google/fake.rs`;
  nothing in the repo may contact Google. The exported calls are in
  `crates/daze-ffi/src/google.rs`.
- `crates/daze-crypto`: encryption, pairing, recovery and request signing, without I/O. Its
  formats are fixed by known-answer tests; `tests/vectors.py` computes the expected values.
- `crates/daze-proto`: the HTTP API and push payloads shared by the server and the devices.
  Its doc comments are the contract, including what the server can see.
- `crates/daze-server`: the alert server (axum, sqlx, Postgres). It stores only ciphertext and
  metadata; its `testing` feature gives other crates an in-process server with fakes.
- `crates/daze-sync`: the device side of the alert server: accounts, pairing, recovery,
  device removal, encrypted records and alert upload. Only its `transport` module talks to the
  server, and no key or device list goes into the database unencrypted.
- `crates/daze-app`: the engine and sync as one. It turns rules, settings, local calendars and
  events into records, gives alerts the account's IDs, publishes them, and decides when to sync.
  Local changes are marked by database triggers (`store/migrations/005_sync.sql`), so a new
  table that should sync needs triggers and a kind of mark. `src/keys.rs` says what a calendar
  is called on every device alike. Never hold a transaction across an `await`.
- `crates/daze-ffi`: the only crate Swift sees, exported with `uniffi` proc-macros.
- `crates/uniffi-bindgen`: the binding generator binary.
- `apple/`: the Xcode project and the local Swift package that wraps the Rust library.
- `docs/google.md`: how Google sign-in works and where the client ID goes.
- `scripts/build-ffi.sh`: builds the Rust library for Apple targets and regenerates the
  Swift bindings. Run it after changing anything exported from `daze-ffi`.

## Rules
- All calendar logic lives in Rust. Swift draws the UI and wraps Apple-only APIs (EventKit,
  Keychain, notifications, background tasks), which it passes into Rust as traits. The core
  never touches them directly.
- `daze-ffi` exposes view-ready data and commands, never SQL rows or provider JSON.
- Every calendar source implements the one `CalendarProvider` trait and declares what it
  supports, so the UI can hide what a calendar can't do.
- Events keep wall-clock time plus a zone. Convert to instants only through
  `model::time::to_instant`, which holds the one daylight saving policy.
- Tokens and keys live in the Keychain, never in SQLite, logs or the repo.
- Nothing tied to one person's accounts goes into git: no team ID, client ID, host name,
  account name or setup notes for someone's own accounts. Build settings of that kind go in
  `apple/Config/Local.xcconfig` and notes in `docs/private/`, both git-ignored.
- An edit in Daze must never wipe a provider field Daze doesn't show: keep `Event::raw`.
- No analytics, ads or third-party crash reporting.
- Declare dependency versions as ranges (`"1"`, `"0.14"`), never exact pins. Keep lockfiles.
- Prefer well-established libraries over obscure ones, and check current docs rather than
  memory for anything version-sensitive.
- Write American English everywhere, including identifiers and UI text.
- App chrome uses no wordmark and no letterform icon.
- Test on the Mac and in the iOS Simulator only. Report anything that only a physical
  device could show as not tested.
- A test checks behavior: something the code does that a mistake could break, observed
  through the code's own interface. Don't write, and delete on sight, tests that assert a
  constant equals itself, restate a literal or a default, check that a type can be built or
  a getter returns what was just set, exercise only a fake or the standard library, or
  repeat what the compiler already guarantees. Reason: such tests cost build and run time
  and attention, and they can't fail when the product is wrong.

## Commands
- `cargo test --workspace --exclude daze-server` runs the Rust tests that need no database.
  `scripts/test-server.sh` runs the server's tests against a throwaway Postgres in Docker
  (start Docker first; with OrbStack, `orb start`). Without `DATABASE_URL` the server's
  database tests fail rather than skip. `scripts/test-sync.sh` does the same for `daze-sync` and
  for whole devices in `daze-app`, running them against the real server in-process. `docs/server.md` covers running it.
- `cargo clippy --workspace --all-targets` must be clean, and run `cargo fmt --all` before
  committing.
- `scripts/build-ffi.sh` then build the `Daze` scheme in `apple/Daze.xcodeproj`. The script
  builds the Mac, iPhone and simulator libraries in release; `--mac` builds only the Mac one
  in debug for quick work, and iOS builds fail until the full build runs again.
- `xcodebuild -project apple/Daze.xcodeproj -scheme Daze -derivedDataPath apple/build
  -destination 'platform=macOS' test` builds and runs the Swift tests. For the simulator use
  `-destination 'platform=iOS Simulator,name=iPhone 18 Pro'`.
- Change `Daze.xcodeproj` with the Xcode MCP tools, or `xcrun xcodeproj` (its `pkg`, `target`
  and `setting` subcommands) for what they can't do. Build before closing an MCP workspace:
  closing it right after a settings change discards the change.

## App architecture (`apple/Daze/`)
- `App/`: scenes, `AppModel`, engine bootstrap, Keychain store, toolbar and menu commands.
  `Support/`: dates (`Day`, `DateContext`, `SystemClock`), event colors and wording, error
  wording. `Sidebar/`, `Calendar/`, `Event/`, `Settings/`, `Alerts/` and
  `SystemCalendar/` (iCloud, through EventKit) hold one area each.
  `Sample/` is the debug-only `SampleEngine`; wrap anything that uses it, previews included,
  in `#if DEBUG`.
- `AppModel` is the one state object, in the environment as `@Environment(AppModel.self)`.
  Views read it and call its commands (`AppModel+Events`, `AppModel+Calendars`).
- **Calling the engine:** only through the `EngineClient` actor, which keeps calls off the main
  thread and in order. Use `await model.perform(.saveEvent) { try $0.saveEvent(…) }`, which
  shows a failure as an alert, or `try await model.engine.run { … }` to handle the error where
  you are. `runAsync` is for the network methods. Take values in and out of the closure.
- **Reloading:** don't reload after a command. The engine reports a `ChangeSet`, and `AppModel`
  reloads calendars and visible occurrences. Views that show alert settings use
  `.task(id: model.alertsRevision)`.
- **Errors:** `UserNotice(error, during: activity)` is the only place `DazeError` becomes
  wording. Add an `EngineActivity` case for a new kind of action.
- **Repeating events:** get the `EditScope` from an `EditScopePrompter`. `model.delete` and
  `model.shift` already ask. A sheet owns its own prompter and attaches `.editScopePrompt(_:)`,
  because a dialog can't appear on the window beneath a sheet.
- **Dates:** use `Day` for dates and column math and `DateContext` for zone, locale and first
  weekday, never `Calendar.current` directly. Layout math stays in plain functions with tests.
- **Where pieces plug in:** `EventDetailPopover(occurrence:)`, `EventEditorView(request:)` (shown
  by setting `model.editorRequest`), `SettingsView` (reads `model.settingsDestination`),
  `AlertScheduler.start()` and `alertsMayHaveChanged()`, `MenuBarItem(model:)`, and `WeekView`
  and `DayView` in `CalendarContentView.swift`. Put `.eventInteraction(…)` on any drawn event to
  get selection, the popover, double-click, the context menu and VoiceOver.
- **Mac lifecycle:** on the Mac the model belongs to `AppDelegate` (`Alerts/AppDelegate.swift`),
  which starts the engine without a window so alerts work when none is open. Open the window
  from non-view code with `MainWindowOpener.open()` and an event with
  `model.show(eventID:key:startMs:)`. Don't set the main window's launch behavior to
  `.suppressed`: SwiftUI also applies it to Dock clicks when no window is open.
- **Alerts:** Daze posts each notification itself when it is due and never schedules one with
  the system, so quitting stops alerts and nothing stale fires. Decisions go in `AlertPlan`,
  wording in `AlertWording`, and only `SystemAlertCenter` touches `UNUserNotificationCenter`.
  Test with `AlertBench`, which also accepts the real engine.
- **Editor:** form rules live in `EventForm`, never in its views. Send untouched values back
  unchanged, because the engine compares the draft with what is stored. Date pickers run in
  GMT over `WallTime`, so times a zone skips can still be entered. Word alerts and repeat
  rules with `AlertSpecView.description` and `RepeatRuleView.summary`.
- **iCloud:** `SystemCalendar/` holds everything that touches EventKit. `SystemCalendarBridge`
  copies fields and forwards calls; what they mean is decided in `provider/icloud`, whose docs
  explain event identity and edit scopes. Treat every identifier and field from EventKit as
  chosen by someone else, because shared calendars and invitations are. Only
  `ICloudConnection.connect()` may ask for access, and only from a click. Tests use
  `FakeEventStore`; never make an `EventKitStore` in a test, because it would reach the
  person's own calendars. Daze ignores the alarms on iCloud events and never writes any.
  Guests, the video call, visibility and the kind of event go in `EventForm.extras`, where nil
  means the person left it alone; the editor gets them from `EventForm.Existing`.
- **Links:** open a link that comes from an event only through `WebLink.url`, which allows
  http and https and nothing else.
- **Look:** take spacing, type, radii, lines and colors from `Support/Theme/`, never literals in
  views, and draw a calendar's color only through `EventPalette`. Use Daze's own
  controls from there too: `.buttonStyle(.dazePrimary)`, `.dazeSecondary`, `.dazeQuiet` and
  `.dazeIcon`, `ChoiceMenu` instead of a menu `Picker`, `.toggleStyle(.dazeSwitch)` and
  `.fieldSurface(_:)`. Rows in the editor are `EditorRow`, or
  `EditorChoiceRow` for one that is a single menu. `design/ui/README.md` has the
  reasoning.
- **Time grid:** drag and layout math are plain functions in `Calendar/TimeGrid`. Gestures only
  pass positions to `GridDragSession`; new drag behavior goes in `TimeDrag` with a test. The
  grid uses clock time (`WallSpan`), never elapsed time. Views that show the current time
  use `clock.now(_:)` so tests can fix it.
- **Gotchas:** Swift file names must be unique across the whole app target, even in different
  folders. `KeyEquivalent.delete` doesn't match the Delete key in a button shortcut; use
  `"\u{7F}"`. To look at a view from a test, record an image with Swift Testing's
  `Attachment.record` and export it with `xcrun xcresulttool export attachments`; the app's
  sandbox container can't be read from outside.
- **On-screen checks:** launch with `open -g` so Daze never takes focus. Clicks, drags and
  sheets can be driven in the background; popovers open in a separate window that a
  background capture doesn't show.
- **Settings:** pages run commands through `SettingsCommands` and `OptimisticValue`, not
  `AppModel.perform`, whose alert would appear on the main window. `settingsDestination` both
  opens a page and tracks where the settings window is. `AlertListEditor` is the alert-list
  control for settings. `LoginItem.service()` returns an inert stand-in in tests and sample
  runs, so neither touches the Mac's login items; `TemporaryEngine` gives tests a real engine.
- **Engine protocol:** `SampleEngine` conforms to the generated `DazeEngineProtocol`, so every
  method added to `DazeEngine` needs a counterpart there (`Sample/SampleEngine+Google.swift`
  shows the shape), or the app stops compiling.
- **Google** (`Google/`): `GoogleAccounts`, at `model.google`, holds accounts, sync status and
  problems, and is the only place that signs in. It rereads on every `ChangeSet`. Views take what
  a calendar allows from `google.rights(to:)`, not from its capabilities, because those don't
  know which permissions the person withheld. The client ID is the build setting
  `DAZE_GOOGLE_CLIENT_ID` (`docs/google.md`); without one, hide or explain, never fail on a
  click. Resolve a sync problem with `google.settle`. Never contact Google from a test: use
  `GoogleBench`, or the real engine only for answers it gives before it uses the network.
- **Sync:** `DazeEngine` syncs by itself once `EngineConfig.syncServer` is set and there is an
  account; without a server every sync call throws `SyncError.NoServer`. Pass a push to
  `handlePush` before acting on its notification. The notification extension calls only
  `openPushedAlert`.
- **iPhone** (`Phone/`): `PhoneRoot` holds the one navigation stack and the sheets.
  `PhonePosition` decides what each view's pages cover and `PhoneCalendar` moves through them,
  loads their days and saves the view and day; both compile and are tested on the Mac, as does
  `Agenda`. Lay out by width (`PhonePosition.wideWidth`), never by device or orientation.
  `DayPager` places pages by exact offset, because a lazy stack opened on the wrong one. Touches on
  the grid and the all-day row go through `TouchDrag` to the same `GridDragSession` as the pointer, and
  `EdgeScroll` decides when a drag scrolls the grid. A list whose rows open on a tap needs
  `.gesture(SidewaysSwipe())`, because a button in a vertical list takes a sideways swipe for a
  tap. Give every sheet with buttons in its bar `.keepsBarButtons()`, because a short screen hides
  the bar while its content scrolls. Give sheets their
  environment by setting it last in `PhoneRoot`. Settings pages open through
  `SettingsDestination.phonePath`. `AppModel.becameActive()` is what runs when the app comes back.
- **Shared with the extension** (`apple/Shared/`): compiled into the app and the notification
  extension, so nothing there may need the engine, a database or the network. Dates, alert
  wording and the Keychain store are there.
- **Notification extension** (`apple/DazeNotifications/`, iPhone only): calls `openPushedAlert`
  and nothing else in the engine, and reads `sync-alert-keys` and nothing else in the Keychain;
  `AlertKeySecrets` refuses the rest. What it does is in `PushedAlertContent`, which tests reach.
  If anything fails or time runs out it delivers the notification as the server sent it.
- **Pushed alerts** (`Alerts/PushedAlerts.swift`, at `model.pushes`, iPhone only): the iPhone posts
  no alerts itself. This tells the server the push token, or to forget it when notifications are
  off, and passes every push to `handlePush` before anything acts on it. Only a tap may call
  `askPermission()`. `PhoneAppDelegate` leaves pushes out of tests, previews and sample runs. Keep
  the delegate methods in `SystemPushCenter` on the main actor: UIKit stops the app when a
  notification's completion handler is called anywhere else.
- **Scanning** (`Sync/CodeReader.swift`): scanner and typed entry in one model. Ask for the camera
  only from a tap, and call `approve` on a scanned Mac only after the person said they are adding
  it. `simctl push` skips the notification extension, and the simulator has no camera.
- **Views on both platforms:** share a view and put what differs in
  `Support/PlatformControls.swift`: Daze's own buttons, menus and switch are sized for a pointer,
  so its helpers give iPhone the system's. The editor's rows are shared (`EditorRow`); only
  their container differs. For a menu in Settings use
  `FormPicker`, or `PhrasePicker` inside a phrase, not `Picker`: at the largest text sizes the
  iPhone's cuts long choices short. Wrap a view in `#if` only when its layout is different.
- **Sync** (`Sync/`): `SyncModel`, at `model.sync`, is the only place that calls the engine's
  sync methods; it rereads the state on every report. `PairingModel`, `RecoveryKeyModel` and
  `RemovalModel` hold each flow's steps and are shared by both platforms, as are the views
  outside `#if os(macOS)`. Show a removal exactly as `Removal.view` has it, and ask for a new
  recovery key only when it says so. Confirm devices only through `reviewDevices()` and
  only on the person's word, because that ends the engine's doubts about them and vouches for a
  replaced recovery key, which has to be asked about first (`keyChanges` on the device
  list). A recovery
  key counts as working only after the engine took it (`installedNewKey`), not once it is
  written down. Attention wording is in `SyncAttentionNotice`. Tests use `SyncBench`.
- **Sync server address:** the build setting `DAZE_SYNC_HOST`; `docs/server.md` also has the
  launch argument for a local server. Without one, sync is off and nothing else changes.
- **Keychain:** only `sync-alert-keys` goes in the shared access group, because the iPhone's
  notification extension reads that and nothing else. A Mac build uses the data protection
  keychain only if it carries `Config/Daze.entitlements`, which needs a provisioning profile;
  otherwise it falls back to the login keychain. Report a locked keychain as
  `SecretError.Unavailable`, never as a missing item.
- **Sample data:** run a debug build with `-DazeSampleData YES`:
  `open -n apple/build/Build/Products/Debug/Daze.app --args -DazeSampleData YES`. Previews use
  `.sampleModel()`. Unit tests run inside the app on an empty sample engine, with no window.
