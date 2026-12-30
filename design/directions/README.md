# Design direction

Daze should behave like a Mac app and look like Daze. The current interface borrows Apple Calendar's parts: SF Pro, a source-list sidebar, tinted events with a left bar, a red circle on today, grouped forms, and glass pills on iPhone. All of those go.

The direction is the mix below: the look of Solid and Lanes, and the behavior of Lanes and Panel. The three earlier options it draws on are kept at the end for reference.

## Shared rules

- **Stays native:** window controls, menu bar, keyboard shortcuts, drag and resize, text editing, VoiceOver, Increase Contrast, Reduce Motion, and Dynamic Type.
- **Drawn by Daze:** buttons, menus, pop-ups, date and time pickers, switches, checkboxes, fields, tabs, and dialogs, on both platforms. No system pickers, wheels, grouped lists, or glass.
- **Icons:** Tabler Icons, unchanged, with one from Phosphor bold for settings. See the [comparison](icons-compared.png). No hand-drawn icons and no SF Symbols. (The mockups predate this and show drawn ones.)
- **Flat:** no gradients, blur, or outlines around cards. Only a card floating over the calendar has a shadow, and it is soft.
- **Own typeface:** bundled with the app and open licensed.
- **Today is wider:** the current day gets about twice the width of the others in week view, so overlapping events stay readable.
- **Titles never break mid-word,** and the current-time line passes behind events, never through their text.
- **One meaning per treatment:** filled is confirmed, outlined still needs a reply, pale is free time, struck through is declined, faded is past.
- **Sentence case** in all interface text.

## The mix

### Look

- White window with soft gray, rounded day columns. Today's column and the agenda carry a pale tint of the accent.
- Event colors are the strongest colors on screen. Buttons, the current-time line, and selection use the accent.
- Headings in Gabarito, everything else in Figtree.
- Rounded shapes throughout, and no grid lines or boxes around groups.

### Behavior

- **Agenda:** today's schedule stays at the side of the Mac window. Clicking an event there opens it in place.
- **Event details:** clicking an event in the week opens a card in its color beside it, and the agenda highlights the same event.
- **New event:** a card opens beside the new event in the week. Common choices are pills, and "Custom" opens the rest. A button in its corner enlarges it to a window in front of the calendar, with that day's schedule beside the form. Daze remembers which size was used last.
- **Picking a time:** drag a block along the day, around existing events, or type the time.
- **Calendars:** a button at the foot of the agenda opens them as colored pills. Click one to show or hide it.
- **iPhone:** a floating switcher for Day, Week, Month, and List, with a round button for new events. List is the Mac agenda, including events that open in place.

### Accent

Six accents: Forest (the default), Ink, Cobalt, Plum, Berry, and Tomato. Each has its own dark version. A separate setting, Plain or Tinted, chooses between a white window and one washed in the accent.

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
| Look | White and black with full-strength color blocks and square corners | Pistachio and forest green, rounded, no grid lines | Maroon panel with peach highlights beside a white calendar |
| Type | Archivo, wide for headings | Gabarito and Figtree | Instrument Sans |
| Calendars | A color strip across the top; click a color to hide it | Colored pills under a small month | One menu at the foot of the panel |
| Event details | A docked panel headed in the event's color | A card in the event's color, beside the event | The event opens in place in the day's agenda |
| New event | In the docked panel | A card with every choice visible as a pill | A dialog with that day's schedule beside the form |
| Picking a time | A grid of hours, then minutes | Drag a block along the day, around existing events | Type it, or pick from a list that shows the duration |
| iPhone navigation | A full-width bar at the bottom | A floating switcher and round add button | Tabs under the header; Today and New event at the bottom |
| Trade-off | The loudest; many calendars crowd the strip | Tints the whole window, and pills take the most space | The panel always takes 300 points on the Mac |

### Mockups

| | Solid | Lanes | Panel |
| --- | --- | --- | --- |
| Mac week | [View](solid-mac-week.png) | [View](lanes-mac-week.png) | [View](panel-mac-week.png) |
| Mac new event | [View](solid-mac-editor.png) | [View](lanes-mac-editor.png) | [View](panel-mac-editor.png) |
| Mac dark | [View](solid-dark.png) | [View](lanes-dark.png) | [View](panel-dark.png) |
| Controls | [View](solid-controls.png) | [View](lanes-controls.png) | [View](panel-controls.png) |
| iPhone day, month, and new event | [View](solid-phone.png) | [View](lanes-phone.png) | [View](panel-phone.png) |

The mockups are HTML in `source/`. Render them again with `~/.venvs/tools/bin/python design/directions/source/shoot.py`, which needs Google Chrome and a connection for the fonts.
