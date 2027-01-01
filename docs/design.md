# Daze interface

## Design rules

- **Platform integration vs. custom UI:** Window controls, the menu bar, keyboard shortcuts, text editing, context menus, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type remain system-native. All other controls and surfaces are custom-rendered by Daze.
- **Edges:** Scrolling content fades at an edge where it continues, and is never sliced off. Backgrounds and anything pinned to the edge do not fade. An event that continues past the days on screen has a flat side that fades out.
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
- **Rows:** A row that opens something and can be turned on or off has its name and status on the left, a small arrow, and a switch on the right. Deleting is inside what the row opens.
- **Switches and checkboxes** (`DazeToggles`), **fields** (`fieldSurface(_:)`), and **forms** (`.formStyle(.daze)`).

`Theme.Control` defines control dimensions, using larger touch targets on iPhone.

## Motion

- **Direction:** Periods slide in from their chronological side, opening a day zooms into its cell, and cards scale from their trigger control or event.
- **Speed:** Hover and press feedback runs in ~0.1 s, cards and rows in ~0.25 s, and page transitions in ~0.33 s; dismissals are faster than entrances.
- **Gestures:** Pages track gesture movement and commit when a swipe crosses the distance or velocity threshold. Hour labels stay fixed while day columns scroll, and bounce is disabled along non-scrolling axes.
- **Continuity:** An event that changes time or day animates to its new position. A preview stays on screen until the saved event replaces it.
- **Reduce Motion:** No sliding, zooming, or scaling; transitions apply immediately or cross-fade.

## Mac

An update appears as a small pill in the bottom trailing corner of the calendar, never as a window or dialog. It shows one short line per step, with at most one action and a close button, and its width follows the text while its trailing edge stays in place. Selecting the line opens the release notes, or the reason an update failed, in a card. "Daze is up to date" disappears by itself.

The header title and controls align vertically with the window controls whether the sidebar is shown or hidden. Today's agenda sits in a collapsible sidebar toggled via ⌘S or a button beside the window controls, where selecting an event expands it inline. While the day's reminders are below the visible part of the sidebar, their heading stays at the bottom with the number still to do; selecting it scrolls to them. Selecting an event in the calendar opens a detail card in that event's color adjacent to it. Creating an event opens an editor card next to its slot in the calendar; an expand button enlarges the card into a centered panel over the calendar alongside that day's schedule, and Daze persists the last-used editor size.

On a trackpad, horizontal swipes in day or week view move to the next or previous day or week. Pinching outward zooms from month to week to day at the hovered day; pinching inward zooms back out.

Text within a column aligns to a single leading edge: the day number, all-day bars, reminders, and overflow label ("4 more") in week view, and event and reminder titles in month view. Selecting an event in the calendar does not shift its title.

In the day and week grids, events and reminders at the same time share the width. What does not fit at a readable width goes behind "+N more", and the selected or edited event always shows.

In narrow windows, day names, the header title, and the view switcher collapse to compact forms.

## iPhone

Layouts and interactions follow the usual conventions of iPhone calendars; only the visual style is Daze's own.

The header shows the month with an arrow, which opens a date picker, then search and settings. A Today button appears beside them while today is off screen. The view switcher names its views: Day, Week, Month, and List. It sits at the bottom with the new-event button, over a fade, and moves into the header in landscape and on short screens. Horizontal swipes advance or go back by one page (one day or one week).

- **Day** shows one full-width day under a strip of its week. Tapping a day in the strip shows it, and swiping the strip moves by a week.
- **Week** shows seven days. Upright, it uses compact sizes and fades titles instead of cutting them with an ellipsis.
- **Month** fills the screen with each day's events by title. Tapping a day opens it.
- **List** shows events by day and loads more by itself near either end.

Daze opens on today. Events open in a bottom card, with an Edit button beside "…", above the title at accessibility text sizes.

Editors show one row per setting, with its value on the right. Custom repeat and custom alerts open a page that can be canceled, and location and notes are always shown. Tapping outside a field or dragging the form closes the keyboard or number pad.
