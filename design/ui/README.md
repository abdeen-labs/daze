# Daze interface

`before-after.png` compares the calendar before and after the initial redesign using the same sample data and timestamp. `before-after-2.png` compares the second pass, which put weekday names and dates on a single line and introduced custom buttons, menus, and switches; its "before" matches the "after" of the first comparison. The black pill in the older toolbars is an offscreen rendering artifact. The remaining images show the current UI, one file per view and appearance. The `-google` captures show Google calendars: `editor-google` shows a new event with an event type, guests, and a video call, and `editor-google-focus` shows an existing focus time event. Images in `google/` show the same screens before the second pass. `sync/` contains the Sync settings page and its sheets using sample devices, codes, and keys. Nothing opens the `key-change` sheets until the engine reports replaced recovery keys. Note that offscreen capture renders gray placeholder text darker than it appears on screen.

## Design principles

- **Accent bar:** A short, rounded vertical bar in full-strength color (derived from the haze bands in the app icon) marks event blocks, all-day bars, and titles in event details and the editor.
- **Accent color:** Vermilion is reserved for current-time and active UI states (today's date number, the current-time indicator, the selected day, primary buttons, and enabled switches). All other colors represent calendars.
- **Event blocks:** Events use a soft background fill with high-contrast text (near-black in light mode, near-white in dark mode) and lower-emphasis time and location labels. As a block narrows, the time drops first, then the title truncates.
- **Calendar grid:** Hour lines are subtle, day dividers are lighter still, and weekend and today columns use minimal shading. Increase Contrast strengthens all of these.
- **Day headers:** Weekday and date share a single line, left-aligned with the event columns below.

## Controls

Daze uses custom-drawn controls for a distinct visual identity. Menus, sheets, alerts, date fields, and the sidebar toggle remain native system controls.

- **Buttons** (`DazeButtonStyle`): Primary uses the accent fill with white text for the main action in a window or sheet. Secondary uses a soft neutral fill. Quiet renders text or an icon alone, adding a background fill only on hover. All variants share a rounded-rectangle shape.
- **Menus** (`ChoiceMenu`): Displays the current selection and a small chevron, plus a color swatch for calendar pickers.
- **View switcher** (`SegmentedChoice`): Text labels with a soft highlight fill behind the active option that slides between segments unless Reduce Motion is enabled. Exposed as a single keyboard-focusable control navigable with arrow keys.
- **Switch** (`DazeSwitchStyle`): Uses square corners matching the calendar swatches.
- **Fields** (`fieldSurface(_:)`): Soft background fill with an accent-colored outline while focused.

Controls live in the native window toolbar with glass styling disabled, so window dragging, double-click zoom, full-screen behavior, and the sidebar toggle remain native system controls. The system draws the keyboard focus ring around each control's shape; the segmented control replicates that focus ring. Increase Contrast adds an outline to filled controls.

The event editor leads with a large title field followed by three-column rows (icon, label, and control), with hairlines separating groups. Settings uses native grouped forms with standard pickers, switches, and checkboxes, paired with Daze's button styles.

## Tokens

In `apple/Daze/Support/Theme/`: `Theme` defines spacing, corner radii, typography, and view dimensions; `ControlFace` renders buttons and menus across interaction states; `ThemeColors` defines accent colors, grid line opacities, and day shading; `CalendarSwatch` defines the preset calendar colors. `EventPalette` in `Support/EventColor.swift` maps a stored hex color to rendered bar, fill, and text colors.

## Accent

| | Light | Dark | Light, more contrast | Dark, more contrast |
| --- | --- | --- | --- | --- |
| `AccentColor`, behind white text | `#C63D1C` | `#D0421F` | `#9E2D10` | `#B5371A` |
| `AccentInk`, text and lines | `#C63D1C` | `#FF7A57` | `#9E2D10` | `#FFA48C` |

The app icon's `#EE4F2E` reaches only 3.6:1 contrast behind white text, so the UI fill is darkened. In dark mode, no single value meets contrast requirements both behind white text and as foreground text, so `AccentColor` and `AccentInk` are separate tokens. Native controls follow the accent color configured in System Settings, which defaults to Daze's accent when set to Multicolor.

## Calendar colors

The engine stores the original hex color, which selects the matching row below. Each preset defines a bar, fill, and text color. Fills and text share nearly uniform lightness across calendars (selected in OKLCH) for balanced visual weight. Titles reach at least 8:1 contrast against their fill and timestamps at least 4.5:1; tests enforce the 4.5:1 floor. Arbitrary custom colors are mapped to the same three roles in `EventPalette`.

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

`phone/sync/` contains screenshots of the account, pairing, and removal screens on iPhone 18 Pro (captured from tests with sample data) and `duo-` captures from iPhone Duo's narrow outer screen. At the largest Dynamic Type sizes, notice icons are hidden to give text the full width. Files ending in `-2` show the scrolled state of the same screen.
