# Daze interface

`before-after.png` compares the calendar before and after this design, with the same sample data at the same time. `before-after-2.png` compares the second pass, which put the week's day names on one line and replaced the system's buttons, menus and switches; its "before" is the "after" of the first. The black pill in its old toolbars is an error of rendering without a screen. The other images are the current look, one file per view and appearance. The `-google` ones show Google calendars: `editor-google` is a new event with a kind, guests and a video call, and `editor-google-focus` an existing focus time. The images in `google/` show the same screens before they took on the second pass. `sync/` has the Sync page of the settings and its sheets, with made-up devices, codes and keys. Nothing opens the `key-change` sheets until the engine reports replaced recovery keys. The capture draws gray placeholder text too dark.

## Ideas

- One motif: a short rounded band of full-strength color, taken from the haze bands in the app icon. It marks event blocks, all-day bars, and the title in details and the editor.
- The app's vermilion only says "now" and "here": today's number, the current time, the selected day, primary buttons and switches that are on. Everything else in color is a calendar.
- Titles come first. An event is a soft fill with near-black or near-white text; the time and place are quieter. When a block gets narrow the time goes first, then the title is cut at the edge.
- The grid stays in the background: hour lines are faint, day lines fainter, and weekends and today have only a trace of shading. Increase Contrast strengthens all of them.
- Weekday and date share one line and start where the events below them do.

## Controls

Daze draws its own controls, so it doesn't read as a system app. The menus they open, the sheets and alerts around them, the date fields and the sidebar toggle stay the system's.

- **Buttons** (`DazeButtonStyle`): primary is the accent with white words, for the one thing a window or sheet is for. Secondary is a soft neutral fill. Quiet is words or a symbol alone, with the fill only under the pointer. All share one shape, a rounded rectangle.
- **Menus** (`ChoiceMenu`): the current choice and a small chevron, with the calendar's swatch where it is a calendar.
- **View switcher** (`SegmentedChoice`): words, with a soft fill behind the chosen one that slides unless Reduce Motion is on. The keyboard reaches it as one control, and the arrow keys choose.
- **Switch** (`DazeSwitchStyle`): square corners like the calendar swatches.
- **Fields** (`fieldSurface(_:)`): a soft fill, outlined in the accent while typing.

They are in the window's real toolbar with its glass turned off, so dragging, double-clicking, full screen and the sidebar toggle stay the system's. The system also draws the keyboard focus ring, around the control's own shape; the control strip imitates it. Increase Contrast adds an outline to filled controls.

The editor is a large title, then rows in three columns: symbol, label and control. Hairlines part the groups. Settings keeps the system's grouped forms, with their own pickers, switches and checkboxes, and uses Daze's buttons in them.

## Tokens

In `apple/Daze/Support/Theme/`: `Theme` has spacing, corner radii, type and the sizes of each view; `ControlFace` draws every button and menu in each state; `ThemeColors` has the accent, line strengths and day shading; `CalendarSwatch` has the calendar colors. `EventPalette` in `Support/EventColor.swift` turns a stored color into what gets drawn.

## Accent

| | Light | Dark | Light, more contrast | Dark, more contrast |
| --- | --- | --- | --- | --- |
| `AccentColor`, behind white text | `#C63D1C` | `#D0421F` | `#9E2D10` | `#B5371A` |
| `AccentInk`, text and lines | `#C63D1C` | `#FF7A57` | `#9E2D10` | `#FFA48C` |

The icon's own `#EE4F2E` reaches only 3.6:1 under white text, so the fill is a little deeper. In dark mode no single value works both under white text and as text, so there are two. System controls follow the accent color chosen in System Settings, which is Daze's own when it is set to Multicolor.

## Calendar colors

The engine still stores the original color, which picks the row. Each has a bar, a fill and a text color. Fills and text have nearly the same lightness for every calendar (chosen in OKLCH), so none shouts over another. Titles reach at least 8:1 on their fill and times 4.5:1; tests check the 4.5:1 floor. Any other color goes through the same roles, derived in `EventPalette`.

| Name | Stored | Light bar | Light fill | Light text | Dark bar | Dark fill | Dark text |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Blue | `#1A73E8` | `#2B7AD6` | `#DDEBFE` | `#10335D` | `#64A1EE` | `#1E3758` | `#DFEDFF` |
| Green | `#33B679` | `#249057` | `#D1F4DC` | `#003E20` | `#5BC083` | `#154027` | `#DAF3E1` |
| Orange | `#F4511E` | `#DC701C` | `#FFE3D4` | `#522401` | `#F39254` | `#532A0E` | `#FEE6D8` |
| Purple | `#8E24AA` | `#9550BB` | `#F3E2FE` | `#412452` | `#BB83DD` | `#422C4F` | `#F3E5FD` |
| Red | `#D50000` | `#CF3546` | `#FFE2E1` | `#561D20` | `#EA696E` | `#542728` | `#FEE4E3` |
| Yellow | `#F6BF26` | `#B68B05` | `#FCE7BA` | `#413001` | `#ECBD4A` | `#54400E` | `#F6EAD1` |
| Teal | `#00897B` | `#0A8C89` | `#C6F4F2` | `#003B3A` | `#51BFBB` | `#03403E` | `#D2F3F1` |
| Pink | `#D81B60` | `#D14693` | `#FFE0ED` | `#511D39` | `#EC7DB5` | `#50273B` | `#FFE2EE` |
| Indigo | `#3F51B5` | `#5658C8` | `#E4E8FE` | `#2A2C5D` | `#858EED` | `#2F3358` | `#E6EAFE` |
| Brown | `#795548` | `#7F5A3C` | `#F7E6D8` | `#442D19` | `#AE8A6D` | `#453223` | `#F5E8DF` |
| Gray | `#616161` | `#6D7279` | `#E7EAED` | `#303338` | `#9A9FA6` | `#34373B` | `#E9EBEE` |

## Sync on iPhone

`phone/sync/` has the account, pairing and removal screens on iPhone 18 Pro, recorded from tests with sample data, and `duo-` images from iPhone Duo's narrow outer screen. In the largest text sizes the symbol beside a notice goes away to leave its words the width, and a `-2` image is the same page scrolled.
