# Daze app icon candidates

Open `contact-sheet.png` to compare all four candidates across sizes on light and dark backgrounds, including dark, tinted, and clear appearances.

| | Name | Concept | Palette |
| --- | --- | --- | --- |
| 1 | **Haze Line** | A sun dissolving into horizontal haze bands arranged like calendar event bars. | Vermilion `#EE4F2E` fading to peach `#F6AE80`, on cream |
| 2 | **Bright Day** | A grid of days with today highlighted and surrounding days shrinking with distance. | Amber `#FFC24B` and pale aqua `#BFE3E0`, on deep teal |
| 3 | **Long Exposure** | Five overlapping sun positions along an ascending arc representing time passing. | Honey `#FFC76E` through coral and mauve to dusk blue, on indigo |
| 4 | **Daydream** | A closed eye doubling as a low sun, with eyelashes forming sun rays. | Plum `#2B1F4B` on marigold |

## Recommendation

**Haze Line** is the primary choice. It combines the sun/haze motif with a calendar layout and remains legible at 16 px. While a sun over horizontal bands is a common motif, the staggered event-bar proportions distinguish it.

**Daydream** is the runner-up. It is the most distinctive candidate, but it has the weakest visual tie to a calendar and could be mistaken for a sleep app.

**Bright Day** is the most literal calendar mark, though at 16 px it simplifies to a uniform dot grid with one highlighted cell. **Long Exposure** reads most cleanly at 16 px, but can look like a comet.

## Files

- `<name>.svg` and `<name>-dark.svg`: 1024×1024 master files. Each top-level group is one layer, ordered back to front. Artwork is square and flat because the system applies the rounded mask, highlights, and shadows.
- `composer/<name>.icon`: Icon Composer documents generated from the masters with light, dark, and tinted color variants configured.
- `previews/`: PNG renders at 1024, 256, 64, 32, and 16 px (light and dark), plus tinted and clear variants at 256 px.
- `render.py`: Rebuilds `composer/`, `previews/`, and `contact-sheet.png` after master SVGs change. It replaces both directories, overwriting any manual Icon Composer edits. Run with `~/.venvs/tools/bin/python design/icon/render.py`.

## Adopting the chosen icon

1. Copy the chosen `.icon` document next to the app sources as `AppIcon.icon`.
2. Open it in Icon Composer and adjust glass, shadow, and translucency settings.
3. Add it to the `Daze` target and ensure the target's app icon setting is `AppIcon`. One file covers both macOS and iOS and supersedes any app icon in the asset catalog.
4. Build and verify in the macOS Dock and the iOS Simulator Home Screen across light, dark, clear, and tinted appearances.
