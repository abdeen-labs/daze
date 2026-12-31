# Daze interface

## Design rules

- **Platform integration vs. custom UI:** Window controls, the menu bar, keyboard shortcuts, text editing, context menus, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type remain system-native. All other controls and surfaces are custom-rendered by Daze.
- **Color hierarchy:** The window background is white with soft gray day columns, leaving event colors as the highest-saturation elements. The accent color is reserved for today, the current-time indicator, selection, and primary buttons.
- **Surfaces and elevation:** Controls and cards use flat, rounded geometry with no card borders, no group boxes, and no grid lines except in day view. Only floating overlays cast a shadow.
- **Event state styling:** Each visual treatment maps to one state: filled for confirmed, outlined for awaiting reply, pale for free time, struck through for declined, and faded for past events.
- **Birthdays:** A birthday keeps its calendar's color and gets a gift in front of its title. Its card opens with a large gift in a circle.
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
- **Entering a time:** On macOS, `TimeField` is a text field. On iPhone it opens Daze's number pad (`TimePad`) in place of the system keyboard: digits, delete, quarter hours, and AM/PM on a 12-hour clock. Next moves from the start time to the end time.
- **Choices:** `ChoicePills` presents a small set of options inline, and `SegmentedChoice` switches views.
- **Merging a calendar:** Offered on the calendar's settings page and in the dialog for deleting it. A card asks for the other calendar. The settings page then shows the progress, or why some events stayed.
- **The account:** A warning on the Sync page is a title, a sentence or two, and at most one button. Removing a device, signing out, and deleting the account each take one question. A new recovery key gets a sheet of its own.
- **Switches and checkboxes** (`DazeToggles`), **fields** (`fieldSurface(_:)`), and **forms** (`.formStyle(.daze)`).

`Theme.Control` defines control dimensions, using larger touch targets on iPhone.

## Motion

- **Direction:** Periods slide in from their chronological side, opening a day zooms into its cell, and cards scale from their trigger control or event.
- **Speed:** Hover and press feedback runs in ~0.1 s, cards and rows in ~0.25 s, and page transitions in ~0.33 s; dismissals are faster than entrances.
- **Gestures:** Pages track gesture movement and commit when a swipe crosses the distance or velocity threshold. Hour labels stay fixed while day columns scroll, and bounce is disabled along non-scrolling axes.
- **Continuity:** An event that changes time or day animates to its new position. A preview stays on screen until the saved event replaces it.
- **Reduce Motion:** No sliding, zooming, or scaling; transitions apply immediately or cross-fade.

## Mac

The header's title and controls share one center line with the window's own buttons, with the side column shown or hidden. Today's agenda sits in a side column, which ⌘S and a button beside the window's own buttons show and hide, and where selecting an event expands it inline. Selecting an event in the calendar opens a detail card in that event's color adjacent to it. Creating an event opens an editor card next to its slot in the calendar; an expand button enlarges the card into a centered panel over the calendar alongside that day's schedule, and Daze persists the last-used editor size.

On a trackpad, horizontal swipes in day or week view move to the next or previous day or week. Pinching outward zooms from month to week to day at the hovered day; pinching inward zooms back out.

Text in a group starts at one edge: a day's number, its all-day bars, their reminders, and "4 more" in week view, and event and reminder titles in month view. Selecting an event in the calendar never moves its title.

In narrow windows, day names, the header title, and the view switcher collapse to compact forms.

## iPhone

The date appears as the header title with search and settings buttons next to it. The view switcher and new-event button float at the bottom of the screen, moving into the header in landscape / on short screens. Events open in a bottom card, and the day view peeks the edge of the next day. Horizontal swipes advance or go back by one page (one day, three days, or one week).
