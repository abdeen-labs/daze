# Daze app icon candidates

Open `contact-sheet.png` first. It shows all four at several sizes on light and dark backgrounds, with the dark, tinted and clear appearances.

| | Name | Idea | Palette |
| --- | --- | --- | --- |
| 1 | **Haze Line** | A sun dissolves into bands of haze, and the bands are laid out like events on a calendar. | Vermilion `#EE4F2E` fading to peach `#F6AE80`, on cream |
| 2 | **Bright Day** | A field of days, with today glowing and the others shrinking as they get farther from it. | Amber `#FFC24B` and pale aqua `#BFE3E0`, on deep teal |
| 3 | **Long Exposure** | One sun photographed five times as it climbs, so the passing of time becomes a single shape. | Honey `#FFC76E` back through coral and mauve to dusk blue, on indigo |
| 4 | **Daydream** | A closed, daydreaming eye that is also a low sun, its lashes the rays. | Plum `#2B1F4B` on marigold |

## Recommendation

**Haze Line.** It is the only one that says day, haze and schedule in one picture, and it keeps its shape at 16 pixels. Its weak point is that a sun over bands is a familiar subject; the staggered event bars are what make it Daze's.

**Daydream** is the runner-up. It is the most distinctive and has the most personality, but it says "calendar" least and could be taken for a sleep app.

Bright Day is the most literal calendar, though at 16 pixels its dots become an even grid with one lit cell. Long Exposure is the cleanest at 16 pixels, but some people will see a comet.

## Files

- `<name>.svg` and `<name>-dark.svg`: the 1024×1024 masters. Each top-level group is one layer, numbered back to front. They are square and flat, because the system adds the rounded shape, highlights and shadows.
- `composer/<name>.icon`: Icon Composer documents built from the masters, with light, dark and tinted colors set.
- `previews/`: renders at 1024, 256, 64, 32 and 16 pixels, light and dark, plus tinted and clear at 256.
- `render.py`: rebuilds `composer/`, `previews/` and the contact sheet after a master changes. It replaces both folders, so changes made in Icon Composer are lost if it runs again. Run it with `~/.venvs/tools/bin/python design/icon/render.py`.

## Turning the chosen one into the app icon

1. Copy its `.icon` document next to the app sources as `AppIcon.icon`.
2. Open it in Icon Composer and tune the glass, shadow and translucency by eye.
3. Add it to the `Daze` target and make sure the target's app icon setting is `AppIcon`. One file covers the Mac and iPhone, and it takes over from any app icon in the asset catalog.
4. Build, then check the Mac Dock and the iOS Simulator's Home Screen in the light, dark, clear and tinted appearances.
