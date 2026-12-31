# Daze interface

This documents the current interface implementation. The design specification and mockups are in [`design/directions`](../directions/README.md).

The images in this folder show the previous interface before the redesign. `before-after.png` and `before-after-2.png` compare its two earlier versions.

## Design rules

- **Platform integration vs. custom UI:** Window controls, the menu bar, keyboard shortcuts, text editing, context menus, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type remain system-native. All other controls and surfaces are custom-rendered by Daze.
- **Color hierarchy:** The window background is white with soft gray day columns, leaving event colors as the highest-saturation elements. The accent color is reserved for today, the current-time indicator, selection, and primary buttons.
- **Surfaces and elevation:** Controls and cards use flat, rounded geometry with no card borders, no grid lines, and no group boxes. Only floating overlays cast a shadow.
- **Event state styling:** Each visual treatment maps to one state: filled for confirmed, outlined for awaiting reply, pale for free time, struck through for declined, and faded for past events.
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
- **Choices:** `ChoicePills` presents a small set of options inline, and `SegmentedChoice` switches views.
- **Switches and checkboxes** (`DazeToggles`), **fields** (`fieldSurface(_:)`), and **forms** (`.formStyle(.daze)`).

`Theme.Control` defines control dimensions, using larger touch targets on iPhone.

## Motion

- **Direction:** Movement shows where things come from. The next period slides in from the side it lies on, opening a day zooms into its cell, and a card grows from the control or event that opened it.
- **Speed:** Hover and press feedback takes about 0.1 seconds, cards and rows about a quarter of a second, and whole pages about a third. Leaving is faster than arriving.
- **Gestures:** Pages follow the fingers, and turn when a swipe goes far or fast enough. The hours stay in place while days move beside them, and nothing bounces in a direction it can't scroll.
- **Continuity:** An event that changes time or day glides to its new place. A preview stays on screen until the saved event replaces it.
- **Reduce Motion:** Nothing slides, zooms, or grows. Changes appear at once or fade.

## Mac

Today's agenda sits in a side column, where selecting an event expands it inline. Selecting an event in the calendar opens a detail card in that event's color adjacent to it. Creating an event opens an editor card next to its slot in the calendar; an expand button enlarges the card into a centered panel over the calendar alongside that day's schedule, and Daze persists the last-used editor size.

On a trackpad, swiping sideways in the day or week view moves to the next or previous day or week. Pinching open goes from the month to a week to a day, at the day under the pointer, and pinching closed goes back.

In narrow windows, day names, the header title, and the view switcher collapse to compact forms.

## iPhone

The date appears as the header title with search and settings buttons next to it. The view switcher and new-event button float at the bottom of the screen, moving into the header in landscape / on short screens. Events open in a bottom card, and the day view peeks the edge of the next day. Swiping sideways moves to the next or previous day, or by the number of days on screen.
