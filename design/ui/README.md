# Daze interface

This describes the interface as built. The direction it follows, with mockups, is in [`design/directions`](../directions/README.md).

The images in this folder show the previous interface, from before that direction. `before-after.png` and `before-after-2.png` compare its two versions.

## Principles

- **Native to the Mac without looking like an Apple app.** Window controls, the menu bar, keyboard shortcuts, text editing, right-click menus, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type are the system's. Everything else on screen is drawn by Daze.
- **Events are the strongest color.** The window is white with soft gray day columns. The accent is kept for today, the current time, selection, and main buttons.
- **Flat and rounded.** No outlines around cards, no grid lines, and no boxes around groups. Only something floating over the window has a shadow.
- **One meaning per treatment.** Filled is confirmed, outlined still needs a reply, pale is free time, struck through is declined, and faded is past.

## Color

`DazePalette` works out every color from the user's accent, light or dark mode, the window's background (plain or tinted), and Increase Contrast. Views use the `.daze…` styles.

| Accent | Light | Dark | Tint |
| --- | --- | --- | --- |
| Forest (default) | `#23523A` | `#A9DCB0` | `#DBE5C9` |
| Ink | `#222426` | `#EEEEEA` | `#E3E3DE` |
| Cobalt | `#2C4BD0` | `#A9BCFF` | `#D9E0F8` |
| Plum | `#62307A` | `#DCB5EE` | `#E8DCF0` |
| Berry | `#AB2553` | `#FFB0C6` | `#F6DBE2` |
| Tomato | `#B63616` | `#FFB199` | `#F9DDD1` |

Today's column and the agenda use the tint. `AccentColor` in the asset catalog is Forest, for the few controls the system draws.

The engine stores each calendar's original color. `CalendarTone` turns it into the one Daze draws, light enough for near-black text: the 11 colors Daze offers have a chosen tone, and any other keeps its hue at the same lightness. `EventPalette` then gives the fill, outline, and text for each state of an event.

## Type and icons

Headings are in Gabarito and everything else in Figtree. Both are bundled in `apple/Daze/Fonts` with their licenses (SIL Open Font License). `Theme.Typeface` has the text styles, which follow Dynamic Type on iPhone.

Icons are Tabler Icons, with `settings` from Phosphor's bold weight. `DazeIcon` lists them, and their licenses are in `apple/Daze/Licenses`.

## Controls

All in `apple/Daze/Support/Theme`:

- **Buttons** (`DazeButtonStyle`): primary is filled with the accent, secondary is soft gray, and quiet has no fill until the pointer is over it.
- **Menus** (`ChoiceMenu` for picking a value, `ActionMenu` for commands), **pickers** (`DayPicker`, `TimeField`), **cards**, and **questions** float inside their window. See `Floating.swift`.
- **Choices**: `ChoicePills` shows a few options at once, and `SegmentedChoice` switches views.
- **Switches and checkboxes** (`DazeToggles`), **fields** (`fieldSurface(_:)`), and **forms** (`.formStyle(.daze)`).

`Theme.Control` has their sizes, which are larger on iPhone.

## Mac

The agenda for today is at the side, and an event there opens in place. In the calendar an event opens as a card in its own color beside it. A new event opens as a card beside its place in the calendar, and a button enlarges the card to a panel in front of the calendar with that day's schedule. Daze remembers the size used last.

In a narrow window the day names, the title, and the view switcher change to shorter forms.

## iPhone

The date is the title, with search and settings beside it. The views and the button for a new event float over the bottom of the screen, or move into the header when the phone is on its side. Events open on a card from the bottom, and the day view shows the edge of the next day.
