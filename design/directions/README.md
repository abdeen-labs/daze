# Design direction

This redesign replaces the previous Apple Calendar-style UI (SF Pro, source-list sidebar, tinted events with a left bar, red circle on today, grouped forms, and iOS glass pills) with custom-rendered controls and visual styling while keeping native platform behavior.

The chosen direction combines the visual styling of **Solid** and **Lanes** with the interaction model of **Lanes** and **Panel**. The three earlier explorations it draws on are documented at the end for reference.

## Shared rules

- **System-native behavior:** Window controls, menu bar, keyboard shortcuts, drag and resize, text editing, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type remain system-native.
- **Custom controls:** Buttons, menus, pop-ups, date and time pickers, switches, checkboxes, fields, tabs, and dialogs are custom-rendered on both platforms. Do not use system pickers, wheels, grouped lists, or glass materials.
- **Icons:** Tabler Icons, unchanged, plus one Phosphor bold icon for settings. See the [comparison](icons-compared.png). No hand-drawn icons and no SF Symbols. (The mockups below predate this decision and still display custom-drawn icons.)
- **Flat surfaces:** No gradients, blur, or borders around cards. Only floating cards cast a soft shadow.
- **Bundled typography:** Open-licensed typefaces bundled with the app.
- **Wider today column:** The current day gets roughly twice the width of other days in week view so overlapping events remain readable.
- **Typography and layering:** Event titles never break mid-word, and the current-time line renders behind events rather than across their text.
- **Event state styling:** Each visual treatment maps to one state: filled for confirmed, outlined for awaiting reply, pale for free time, struck through for declined, and faded for past events.
- **Sentence case:** All interface text uses sentence case.

## The mix

### Look

- White window with soft gray, rounded day columns. Today's column and the agenda use a light tint of the accent color.
- Event colors have the highest saturation on screen; buttons, the current-time line, and selection use the accent color.
- Headings use Gabarito; all other UI text uses Figtree.
- Rounded geometry throughout, with no grid lines or group boxes.

### Behavior

- **Agenda:** Today's schedule stays in a side column of the Mac window. Clicking an event expands its details inline.
- **Event details:** Clicking an event in week view opens an adjacent detail card in the event's color and highlights the corresponding event in the agenda.
- **New event:** An editor card opens adjacent to the new event in week view. Common options appear as pills, and "Custom" reveals the remaining fields. A corner button enlarges the card into a centered panel over the calendar with that day's schedule alongside the form. Daze persists the last-used editor size.
- **Picking a time:** Drag a block along the day around existing events, or type the time directly.
- **Calendars:** A button at the bottom of the agenda displays calendars as colored pills. Click a pill to toggle visibility.
- **iPhone:** A floating switcher for Day, Week, Month, and List, paired with a round button for creating events. List matches the Mac agenda, including inline event expansion.

### Accent

Six accents: Forest (default), Ink, Cobalt, Plum, Berry, and Tomato, each with a dark-mode variant. A separate Plain/Tinted setting chooses between a white window background and an accent-tinted background.

### Mockups

| | |
| --- | --- |
| Mac week with an event open | [View](mix-mac-week.png) |
| Mac event open in the agenda | [View](mix-mac-agenda.png) |
| Mac new event | [View](mix-mac-editor.png) |
| Mac new event, enlarged | [View](mix-mac-editor-large.png) |
| Mac calendars | [View](mix-mac-calendars.png) |
| Mac dark | [View](mix-dark.png) |
| Controls | [View](mix-controls.png) |
| iPhone day, month, and new event | [View](mix-phone.png) |
| iPhone list, calendars, and dark | [View](mix-phone-more.png) |
| Accent settings | [View](mix-appearance.png) |
| Accents compared | [View](mix-accents.png) |

## Earlier options

| | Solid | Lanes | Panel |
| --- | --- | --- | --- |
| Look | White and black with full-strength color blocks and square corners | Pistachio and forest green, rounded, no grid lines | Maroon panel with peach highlights next to a white calendar |
| Type | Archivo, wide for headings | Gabarito and Figtree | Instrument Sans |
| Calendars | A color strip across the top; click a color to hide it | Colored pills under a small month | One menu at the bottom of the panel |
| Event details | A docked panel with a header in the event's color | A card in the event's color, adjacent to the event | Expands inline in the day's agenda |
| New event | In the docked panel | A card with every option visible as a pill | A dialog with that day's schedule next to the form |
| Picking a time | A grid of hours, then minutes | Drag a block along the day, around existing events | Type it, or pick from a list that shows the duration |
| iPhone navigation | A full-width bar at the bottom | A floating switcher and round add button | Tabs under the header; Today and New event at the bottom |
| Trade-off | Highest visual contrast; many calendars crowd the strip | Tints the whole window, and pills take the most space | The panel always takes 300 points on the Mac |

### Mockups

| | Solid | Lanes | Panel |
| --- | --- | --- | --- |
| Mac week | [View](solid-mac-week.png) | [View](lanes-mac-week.png) | [View](panel-mac-week.png) |
| Mac new event | [View](solid-mac-editor.png) | [View](lanes-mac-editor.png) | [View](panel-mac-editor.png) |
| Mac dark | [View](solid-dark.png) | [View](lanes-dark.png) | [View](panel-dark.png) |
| Controls | [View](solid-controls.png) | [View](lanes-controls.png) | [View](panel-controls.png) |
| iPhone day, month, and new event | [View](solid-phone.png) | [View](lanes-phone.png) | [View](panel-phone.png) |

The mockups are HTML files in `source/`. Regenerate them with `~/.venvs/tools/bin/python design/directions/source/shoot.py`, which requires Google Chrome and internet access to load the fonts.
