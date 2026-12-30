# Typefaces to bundle (researched 2026-12-30)

## Recommendation

**First choice: [Figtree](https://fonts.google.com/specimen/Figtree).** A geometric sans with rounded bowls that pairs well with the Haze Line icon, sets text 6–8% narrower than San Francisco (SF) at 12 pt, includes tabular figures, and adds only 63 KB.

**Runner-up: [DM Sans](https://fonts.google.com/specimen/DM+Sans).** Its optical-size axis is tailored for small text and it differs slightly more from SF, but it gives up most of the horizontal space savings, has a taller line height, and its source repository is archived.

At event-label sizes (11–12 pt), Figtree is a subtle shift from SF rather than a dramatic departure; any restrained UI typeface reads similarly at 11 pt, with differences most visible in titles, day-header numbers, and round letterforms. Use a single family throughout the app.

## Finalists

All finalists are licensed under the [SIL Open Font License 1.1](https://openfontlicense.org/) with **no Reserved Font Name** (verified in each `OFL.txt` header in [google/fonts](https://github.com/google/fonts/tree/main/ofl)).

| | Figtree | DM Sans | Instrument Sans | Plus Jakarta Sans | Hanken Grotesk | Google Sans Flex |
|---|---|---|---|---|---|---|
| By | Erik Kennedy | Colophon | R. Fuenzalida, J. Egstad | Tokotype | Alfredo Marco Pradil | Google |
| Axes | wght 300–900 | opsz 9–40, wght 100–1000 | wdth 75–100, wght 400–700 | wght 200–800 | wght 100–900 | opsz 6–144, wght 1–1000, wdth 25–151, ROND 0–100, slnt |
| Italic | yes | yes | yes | yes | yes | slant axis |
| Figure features | `tnum` `pnum` `zero` `case` `frac`, `ss02` disambiguation | `tnum` `pnum` `zero` `case` `frac` | `tnum` `pnum` `zero` `case` (raises colon) | `tnum` `pnum` `zero` `case` `frac` | `tnum` `pnum` `zero` `case` `frac` | `tnum` `zero` `frac`, raises colon between figures automatically |
| Width vs SF, regular, 11 / 12 / 13 pt | −7 / −6 / −5% | −3 / −2 / −1% | −5 / −4 / −3% | −3 / −1 / 0% | −7 / −5 / −4% | +3 / +3 / +3% |
| Same, semibold | −9 / −8 / −7% | −3 / −2 / −1% | −7 / −6 / −5% | −4 / −3 / −2% | −10 / −8 / −7% | +4 / +4 / +4% |
| x-height (SF 0.526) | 0.500 | 0.504 | 0.510 | 0.536 | 0.493 | 0.510 |
| Line height, em (SF 1.18) | 1.20 | 1.30 | 1.22 | 1.26 | 1.30 | 1.25 |
| Coverage | Latin, Latin Ext | Latin, Latin Ext | Latin, Latin Ext | + Vietnamese, Cyrillic Ext only | + Vietnamese, Cyrillic Ext only | + Vietnamese |
| Visual distinction from SF (12 pt) | a little | some | a little | some | very little | clearly |
| Maintenance | fixed April 2025 | archived repo | quiet since June 2023 | quiet since January 2024 | active (September 2026) | active (v6, December 2026) |
| Upright file | 63 KB | 240 KB | 194 KB | 176 KB | 133 KB | 3.9 MB |

Measurement methodology:

- **Width:** One 190-character calendar sentence rendered in Chromium on macOS using Google Fonts web builds, compared against `system-ui`. The SF measurement at 12 pt matched Core Text. Not yet measured in SwiftUI.
- **x-height and line height:** [Capsize metrics](https://github.com/seek-oss/capsize/tree/master/packages/metrics) 4.5.0; SF's x-height is from Core Text. Capsize's own width metric for SF reflects its display variant (about 12% narrower than SF Text at 12 pt) and should not be used for text-width comparisons.
- **Features:** Read from source files in each project's repository rather than compiled font binaries.
- **Sizes:** File sizes from [google/fonts](https://github.com/google/fonts/tree/main/ofl). Both macOS and iOS targets bundle a copy; italics roughly double the footprint and can be omitted.
- **Visual distinction from SF:** Qualitative assessment from side-by-side browser renderings.

## Finalist notes

Specimen links open with prefilled calendar sample text that can be edited on the page. "Used by" indicates the font appeared in that site's live CSS on the research date (marketing sites rather than native apps, unless noted).

**Figtree.** Clean geometric sans with rounded bowls. Strengths: narrow, small file size, clear figures, `ss02` disambiguates `I`, `l`, and `0`, line height close to SF. Weaknesses: x-height is 5% lower than SF, making it appear slightly small at 10–11 pt (increasing size by 0.5 pt offsets most of the width advantage); no optical-size axis; Latin only; lightest weight is 300. A [stem rendering defect](https://github.com/google/fonts/issues/7594) was fixed in version 2.001, so take files from `google/fonts` rather than the 2023 release in the designer's repository. Used by [Wispr Flow](https://wisprflow.ai), [Braindrop](https://braindrop.app), [Shotsy](https://shotsyapp.com). [Specimen](https://fonts.google.com/specimen/Figtree?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**DM Sans.** Low-contrast geometric sans, slightly crisper than Figtree. Strengths: optical-size axis improves legibility at small sizes; weights from 100 to 1000. Weaknesses: 1.30 em line height (14.3 pt at 11 pt, exceeding `Theme.Event.textLine` of 14); with tabular figures, "Wed 13" rendered slightly tight; the [repository](https://github.com/googlefonts/dm-fonts) is archived. Used by [PostHog](https://posthog.com), [Zenchef](https://www.zenchef.com). [Specimen](https://fonts.google.com/specimen/DM+Sans?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Instrument Sans.** Crisp neo-grotesque. Strengths: narrow, includes a width axis that could condense text in narrow blocks, raises colons via `case`. Weaknesses: visually cooler than the icon; caps at Bold (700); no commits since 2023. Used by [Instrument](https://www.instrument.com), its commissioner. [Specimen](https://fonts.google.com/specimen/Instrument+Sans?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Plus Jakarta Sans.** Geometric sans with a tall x-height. Strengths: highest text density per point of x-height among finalists. Weaknesses: at 12 pt with tabular figures, the spacing before `1` nearly collapses ("Wed 13" reads like "Wed13"), which is a significant problem for calendar dates; some stylized letterforms. Used by [Vimcal](https://www.vimcal.com), a calendar app. [Specimen](https://fonts.google.com/specimen/Plus+Jakarta+Sans?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Hanken Grotesk.** Soft, classic grotesque. Strengths: understated, narrow, actively maintained. Weaknesses: least visually distinct from SF; lowest x-height; 1.30 em line height; Greek support added upstream in 2026 may not yet be in the Google Fonts build. Used by [Notionology](https://fontsinuse.com/uses/79549/notionology) (brand identity, per Fonts In Use) and [its foundry](https://hanken.co). [Specimen](https://fonts.google.com/specimen/Hanken+Grotesk?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Google Sans Flex.** Strongest technical feature set: optical size, roundness axis, and automatic raised colons between figures. Weaknesses: strongly associated with Google's brand; wider than SF; 3.9 MB file size. The name is a [Google trademark](https://github.com/googlefonts/googlesans-flex/blob/main/TRADEMARKS.txt) (using the font is permitted, implying endorsement by Google is not). Used by [Google Design](https://design.google)'s site; part of [Google's product type family](https://design.google/library/google-sans-flex-font). [Specimen](https://fonts.google.com/specimen/Google+Sans+Flex?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

## Ruled out

| Face | Reason |
|---|---|
| Inter | Very close to SF; wider |
| Geist | Developer-tool aesthetic; close to SF |
| Public Sans | Neutral UI grotesque; minimal distinction from SF |
| Source Sans 3 | Generic UI grotesque, very long descenders; Reserved Font Name "Source" |
| IBM Plex Sans | Distinct corporate/technical IBM character; Reserved Font Name "Plex" |
| Albert Sans | Similar to Figtree, but wider |
| Schibsted Grotesk | Editorial tone, sharper than the icon; wide |
| Onest | Generic UI neutral |
| Mona Sans, Hubot Sans | Strongly associated with GitHub, tall line metrics; Reserved Font Names "Mona", "Hubot" |
| Red Hat Text | Strong corporate identity; caps at Bold, small x-height |
| Commissioner | Flair axes are overly stylized; plain setting is generic |
| Work Sans | About 10% wider than the finalists |
| Manrope | Semi-mechanical shapes, no italic, tall ascent |
| Outfit, Urbanist | Display geometrics with tight apertures or small x-height |
| Lexend, Sora, Recursive | About 10% wider than the finalists |
| Nunito Sans | Indistinct at small text sizes; long descenders |
| Rubik | Heavily rounded corners look playful; wide |
| Atkinson Hyperlegible Next | Exaggerated disambiguation forms draw distraction; repository archived |
| SN Pro | Narrow and legible, closest non-finalist; small x-height, immature, closely tied to one app |
| Fira Sans | Static files only, dated Mozilla aesthetic |
| Noto Sans, Open Sans | Wide and generic |
| Lato | Static files only; Reserved Font Name "Lato" |
| Karla, Familjen Grotesk, Bricolage Grotesque | Overly stylized for dense UI |
| Wix Madefor Text, Reddit Sans, Funnel Sans, Host Grotesk | Brand-specific or newer faces with no advantage over finalists |
| Satoshi, General Sans, Switzer (Fontshare closed-source) | **License incompatible** |

## Licensing

- The OFL permits bundling in commercial apps and storing font files in a public repository. Include each font's `OFL.txt` with its copyright line in the repository and in the app (such as an acknowledgments screen). Fonts remain under the OFL, not GPL. See [OFL FAQ](https://openfontlicense.org/ofl-faq/) 1.2 and 1.20; [GNU classifies it as a free license](https://www.gnu.org/licenses/license-list.html#SILOFL).
- **Watch out for "free for commercial use" licenses:** The [ITF Free Font License](https://www.fontshare.com/licenses/itf-ffl) 2.0 forbids hosting font files on public servers or repositories and forbids subsetting. Fontshare hosts both ITF and OFL fonts, so check per family.
- **Reserved Font Name:** None of the finalists declares one. A subset or otherwise modified font is a Modified Version ([FAQ](https://openfontlicense.org/ofl-faq/) 2.6, 5.9): it remains under the OFL with the original copyright notice, and must be renamed if the original reserved a font name.
- **App Store GPL note:** Distributing GPL code on the App Store is generally considered to conflict with Apple's terms. The sole copyright holder can ship their own code; before accepting external contributions, add a GPL Section 7 App Store exception.

**Subsetting is unnecessary** for Figtree (63 KB). It would only pay off for Google Sans Flex.

## Single vs. dual typeface

Use one family. Daze has no long-form reading text; its only large text is the period header, day numbers, and the event title in the editor. Regular and semibold weights of a single family already differentiate month from year, and a second display family adds little value while risking visual inconsistency.

## SwiftUI integration

**Bundling.** Add the `.ttf` files and `OFL.txt` to the app target.

| Platform | Info.plist key | Value |
|---|---|---|
| macOS | [`ATSApplicationFontsPath`](https://developer.apple.com/documentation/bundleresources/information-property-list/atsapplicationfontspath) | Folder holding the fonts, relative to `Resources` |
| iOS | [`UIAppFonts`](https://developer.apple.com/documentation/bundleresources/information-property-list/uiappfonts) | Array of file names with extensions |

Daze uses `GENERATE_INFOPLIST_FILE`. Because these keys have no dedicated Xcode build setting, add a minimal `Info.plist` referenced by `INFOPLIST_FILE` (Xcode merges it with the generated plist), placed outside the synchronized `Daze` folder so it is not copied as a resource. Verify where the font files land in the built bundle.

**Names.** `Font.custom(_:size:relativeTo:)` scales with Dynamic Type on iOS ([Apple](https://developer.apple.com/documentation/swiftui/applying-custom-fonts-to-text)); macOS has no Dynamic Type. An unrecognized name silently falls back to the system font. The default PostScript name Google Fonts records for Figtree is `Figtree-Light`, and for DM Sans is `DMSans-9ptRegular`, so set the weight explicitly and verify visually.

**Weights.** Tested on macOS 27 with an installed variable font: `.weight(_:)` on a custom font selects a *named instance* (a missing Medium resolved to Bold). Core Text sets any value on the variation axis directly:

```swift
func daze(_ size: CGFloat, weight: CGFloat) -> Font {
    let descriptor = CTFontDescriptorCreateWithAttributes([
        kCTFontFamilyNameAttribute: "Figtree",
        kCTFontVariationAttribute: [0x7767_6874: weight],  // 'wght'
        kCTFontFeatureSettingsAttribute: [
            [kCTFontOpenTypeFeatureTag: "tnum", kCTFontOpenTypeFeatureValue: 1]
        ],
    ] as CFDictionary)
    return Font(CTFontCreateWithFontDescriptor(descriptor, size, nil))
}
```

Tested with `kCTFontNameAttribute` and another variable font: both the axis value and `tnum` took effect. `Font(CTFont)` does not scale automatically on iOS; pass the size through `@ScaledMetric` or [`UIFontMetrics`](https://developer.apple.com/documentation/uikit/scaling-fonts-automatically).

**Figures.** `.monospacedDigit()` also works on a custom font that supports `tnum` (tested). `case`, `zero`, and `ss02` can be added to the feature array above.

**Controls that remain in SF.** Tested on macOS 27 with a custom font applied to a grouped `Form`:

| Uses the custom font | Remains in SF |
|---|---|
| `Text`, form row labels, section headers, `LabeledContent`, `TextField` | `DatePicker` field, `Picker` value, segmented control, push `Button("…")`, `Menu` label |

- A button whose label is `Text(…).font(…)`, or one with a custom `ButtonStyle`, adopts the custom font.
- Menus, context menus, alerts, confirmation dialogs, the menu bar, notifications, and window chrome stay in SF. On iOS, navigation titles require `UINavigationBarAppearance`.
- **Visual impact:** Unnoticeable in menus and alerts, which users expect to look native. Noticeable in the editor, where labels like "Starts" render in Figtree beside an SF date field. Custom button styles cover buttons; date fields and pickers remain mixed unless replaced, which sacrifices native accessibility and keyboard behavior.

**Fallback.** Missing glyphs fall back to SF. With Figtree, Greek or Cyrillic titles render entirely in SF cleanly. Vietnamese mixes Figtree and SF within words and is noticeable. CJK and emoji use system fonts for all candidates.

**Accessibility.** Bold Text (`\.legibilityWeight`) does not automatically thicken a custom font ([HIG](https://developer.apple.com/design/human-interface-guidelines/typography#Using-custom-fonts)).

## Not verified

- No font file has been downloaded or bundled, and nothing has been rendered in SwiftUI: line clipping, baselines, kerning, named instances, and hinting are untested.
- Width measurements and visual comparisons come from Chromium at a single display scale, not iOS or Windows.
- OpenType feature tags were read from repository sources and may differ from Google Fonts builds.
- `Font.custom` and Core Text lookup by family name `"Figtree"`, and the exact `ATSApplicationFontsPath` value for this project.
- The control matrix is macOS-only (from an offscreen render); iOS controls were not tested.
- Figtree on Windows has an open report of [nested components misdrawing in Office](https://github.com/erikdkennedy/figtree/issues/31).
