# Daze interface

## Design rules

- **Platform integration vs. custom UI:** Window controls, the menu bar, keyboard shortcuts, text editing, context menus, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type remain system-native. All other controls and surfaces are custom-rendered by Daze.
- **Edges:** Scrolling content fades along any edge with overflow rather than hard-clipping. Backgrounds and edge-pinned elements do not fade. Multi-day events extending past the visible range use a flat, faded outer edge.
- **Color hierarchy:** The window background is white with soft gray day columns, leaving event colors as the highest-saturation elements. The accent color is reserved for today, the current-time indicator, selection, and primary buttons.
- **Surfaces and elevation:** Controls and cards use flat, rounded geometry with no card borders, no group boxes, and no grid lines except in day view. Only floating overlays cast a shadow.
- **Event state styling:** Each visual treatment maps to one state: filled for confirmed, outlined for awaiting reply, pale for free time, struck through for declined, and faded for past events.
- **Birthdays:** A birthday uses its calendar's color with a gift icon before its title. Its detail card displays a large circular gift icon at the top.
- **Reminders:** Reminders are never drawn as events. Each renders a circular checkbox in its list color and a title, with no background fill. Completed reminders are struck through and dimmed; overdue reminders display their original due date in the danger color.

## Color

`DazePalette` computes every UI color from the selected accent, light/dark mode, window background mode (plain or tinted), and Increase Contrast. Views consume these colors through the `.daze…` shape styles.

| Accent | Light | Dark | Tint |
| --- | --- | --- | --- |
| Forest (default) | `#23523A` | `#A9DCB0` | `#DBE5C9` |
| Ink | `#222426` | `#EEEEEA` | `#E3E3DE` |
| Cobalt | `#2C4BD0` | `#A9BCFF` | `#D9E0F8` |
| Plum | `#62307A` | `#DCB5EE` | `#E8DCF0` |
| Berry | `#AB2553` | `#FFB0C6` | `#F6DBE2` |
| Tomato | `#B63616` | `#FFB199` | `#F9DDD1` |

Today's column and the agenda use the tint color. `AccentColor` in the asset catalog is set to Forest for the few system-rendered controls.

The engine stores each calendar's original color. `CalendarTone` maps it to a rendered color light enough for near-black text: the 11 preset colors use fixed tones, and any custom color preserves its hue at the same lightness. `EventPalette` derives the fill, outline, and text colors for each event state.

## Type and icons

Headings use Gabarito and body/UI text uses Figtree. Both fonts are bundled in `apple/Daze/Fonts` with their licenses (SIL Open Font License). `Theme.Typeface` defines the text styles and scales with Dynamic Type on iPhone.

Icons come from Tabler Icons, with `settings` from Phosphor's bold weight. `DazeIcon` lists them, and their licenses are in `apple/Daze/Licenses`.

## Controls

All controls live in `apple/Daze/Support/Theme`:

- **Buttons** (`DazeButtonStyle`): primary uses the accent fill, secondary uses soft gray, and quiet has no background fill until hovered.
- **Menus** (`ChoiceMenu` for value selection, `ActionMenu` for commands), **pickers** (`DayPicker`, `TimeField`), **cards**, and **confirmation dialogs** (`.question`) float inside their host window. See `Floating.swift`.
- **Entering a time:** On macOS, `TimeField` is a text field. On iPhone it opens Daze's number pad (`TimePad`) in place of the system keyboard: digits, delete, quarter hours, and AM/PM on a 12-hour clock. Next advances from the start time to the end time.
- **Choices:** `ChoicePills` presents a small set of options inline, and `SegmentedChoice` switches views.
- **Merging a calendar:** Offered on the calendar's settings page and in its delete confirmation dialog. A card prompts for the destination calendar; the settings page then displays merge progress or explains why remaining events could not be moved.
- **Account:** Each warning on the Sync page consists of a title, one or two sentences, and at most one action button. Removing a device, signing out, and deleting the account each use a single confirmation dialog. A new recovery key is presented in a dedicated sheet.
- **Rows:** Toggleable disclosure rows place the title and status on the leading side, followed by a disclosure chevron and a switch on the trailing side. Deletion lives inside the detail view the row opens.
- **Switches and checkboxes** (`DazeToggles`), **fields** (`fieldSurface(_:)`), and **forms** (`.formStyle(.daze)`).

`Theme.Control` defines control dimensions, using larger touch targets on iPhone.

## Motion

- **Direction:** Periods slide in from their chronological side, opening a day zooms into its cell, and cards scale from their trigger control or event.
- **Speed:** Hover and press feedback runs in ~0.1 s, cards and rows in ~0.25 s, and page transitions in ~0.33 s; dismissals are faster than entrances.
- **Gestures:** Pages track gesture movement and commit when a swipe crosses the distance or velocity threshold. Hour labels stay fixed while day columns scroll, and bounce is disabled along non-scrolling axes.
- **Continuity:** An event that changes time or day animates to its new position. A preview stays on screen until the saved event replaces it.
- **Reduce Motion:** No sliding, zooming, or scaling; transitions apply immediately or cross-fade.

## Mac

Updates appear as a compact pill in the bottom-trailing corner of the calendar rather than a modal window or dialog. Each state displays one concise status line, at most one primary action, and a dismiss button; the pill resizes to fit its text while staying anchored to the trailing edge. What’s new opens a card with the release notes, and Details opens one with the error message. The "Daze is up to date" state dismisses automatically.

The header title and controls align vertically with the window controls whether the sidebar is shown or hidden. Today's agenda sits in a collapsible sidebar toggled via ⌘S or a button beside the window controls, where selecting an event expands it inline. When the day's reminders are scrolled below the visible sidebar area, their heading and remaining count stay pinned at the bottom; selecting it scrolls to the reminders section. Selecting an event in the calendar opens a detail card in that event's color adjacent to it. Creating an event opens an editor card next to its slot in the calendar; an expand button enlarges the card into a centered panel over the calendar alongside that day's schedule, and Daze persists the last-used editor size.

On a trackpad, horizontal swipes in day or week view move to the next or previous day or week. Pinching outward zooms from month to week to day at the hovered day; pinching inward zooms back out.

Text within a column aligns to a single leading edge: the day number, all-day bars, reminders, and overflow label ("4 more") in week view, and event and reminder titles in month view. Selecting an event in the calendar does not shift its title.

In day and week grids, concurrent events and reminders share horizontal space. Items that do not fit at a readable width collapse behind "+N more", while the selected or actively edited event always remains visible.

In narrow windows, day names, the header title, and the view switcher collapse to compact forms.

## iPhone

Layouts and interactions follow standard iOS calendar conventions; only the visual styling is custom.

The header displays the active month with a chevron that opens a date picker, followed by search and settings buttons. A Today button appears beside them whenever today is off screen. The view switcher labels its views explicitly (Day, Week, Month, and List), floats at the bottom alongside the new-event button over an edge fade, and moves into the header in landscape or on compact-height screens. Horizontal swipes navigate by one page (one day or one week).

- **Day** displays one full-width day beneath a week strip. Tapping a day in the strip selects it; swiping the strip navigates by week.
- **Week** displays seven days. In portrait orientation, it uses compact metrics and fades overflowing titles instead of truncating with an ellipsis.
- **Month** displays short rows of days above a list of the selected day's events. Each day shows up to four dots in its events' calendar colors, because titles are unreadable at that width. A vertical flick moves one month. Tapping a day selects it, and tapping the selected day opens Day view. Selecting an event in the list expands it inline, as in List. Landscape has no room for the list, so it shows titles in the days, and tapping a day opens it.
- **List** displays events grouped by day and loads additional days automatically near either end. Selecting an event or reminder expands it inline, matching the macOS sidebar, and scrolls the expanded row into view. When an event has guests or notes truncated in the row, Show details opens the full detail card.

Daze launches on today. Selecting an event opens a bottom card with Edit and "…" actions (positioned above the title at accessibility text sizes).

Editors display one row per setting with its value on the trailing side. Custom repeat and custom alert configurations open cancelable subpages; location and notes fields remain visible. Tapping outside a field or scrolling the form dismisses the keyboard or number pad.
