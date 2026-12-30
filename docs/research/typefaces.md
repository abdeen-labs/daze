# Typefaces to bundle (researched 2026-12-30)

## Recommendation

**First choice: [Figtree](https://fonts.google.com/specimen/Figtree).** It is warm and soft in the
way the Haze Line icon is, sets text 6–8% narrower than San Francisco (SF) at 12 pt, has
tabular figures, and adds only 63 KB.

**Runner-up: [DM Sans](https://fonts.google.com/specimen/DM+Sans).** Its optical-size axis is made
for text this small and it differs a little more from SF, but it gives up most of the width gain,
sets taller lines, and its source repository is archived.

Figtree is a modest change at event size, not a transformation. No candidate that stays quiet at
11 pt looks dramatically unlike SF there; the difference shows most in titles, numbers in the day
headers and round letters. Use one family for everything.

## Finalists

All are under the [SIL Open Font License 1.1](https://openfontlicense.org/) with **no Reserved
Font Name** (checked in each `OFL.txt` header in [google/fonts](https://github.com/google/fonts/tree/main/ofl)).

| | Figtree | DM Sans | Instrument Sans | Plus Jakarta Sans | Hanken Grotesk | Google Sans Flex |
|---|---|---|---|---|---|---|
| By | Erik Kennedy | Colophon | R. Fuenzalida, J. Egstad | Tokotype | Alfredo Marco Pradil | Google |
| Axes | wght 300–900 | opsz 9–40, wght 100–1000 | wdth 75–100, wght 400–700 | wght 200–800 | wght 100–900 | opsz 6–144, wght 1–1000, wdth 25–151, ROND 0–100, slnt |
| Italic | yes | yes | yes | yes | yes | slant axis |
| Figure features | `tnum` `pnum` `zero` `case` `frac`, `ss02` disambiguation | `tnum` `pnum` `zero` `case` `frac` | `tnum` `pnum` `zero` `case` (raises colon) | `tnum` `pnum` `zero` `case` `frac` | `tnum` `pnum` `zero` `case` `frac` | `tnum` `zero` `frac`, raises the colon between figures by itself |
| Width vs SF, regular, 11 / 12 / 13 pt | −7 / −6 / −5% | −3 / −2 / −1% | −5 / −4 / −3% | −3 / −1 / 0% | −7 / −5 / −4% | +3 / +3 / +3% |
| Same, semibold | −9 / −8 / −7% | −3 / −2 / −1% | −7 / −6 / −5% | −4 / −3 / −2% | −10 / −8 / −7% | +4 / +4 / +4% |
| x-height (SF 0.526) | 0.500 | 0.504 | 0.510 | 0.536 | 0.493 | 0.510 |
| Line height, em (SF 1.18) | 1.20 | 1.30 | 1.22 | 1.26 | 1.30 | 1.25 |
| Coverage | Latin, Latin Ext | Latin, Latin Ext | Latin, Latin Ext | + Vietnamese, Cyrillic Ext only | + Vietnamese, Cyrillic Ext only | + Vietnamese |
| Unlike SF at 12 pt | a little | some | a little | some | very little | clearly |
| Upkeep | fixed April 2025 | archived repo | quiet since June 2023 | quiet since January 2024 | active (September 2026) | active (v6, December 2026) |
| Upright file | 63 KB | 240 KB | 194 KB | 176 KB | 133 KB | 3.9 MB |

How the numbers were made:

- **Width:** one 190-character calendar sentence set in Chromium on this Mac with the Google Fonts
  web builds, compared with `system-ui`. The SF figure at 12 pt matched a Core Text measurement.
  Not measured in SwiftUI.
- **x-height and line height:** [Capsize metrics](https://github.com/seek-oss/capsize/tree/master/packages/metrics)
  4.5.0; SF's x-height is from Core Text. Capsize's own width figure for SF is its display design,
  about 12% narrower than what SF does at 12 pt, so don't use it to compare text widths.
- **Features:** read from the source files in each project's repository, not from the built fonts.
- **Sizes:** [google/fonts](https://github.com/google/fonts/tree/main/ofl) files. The Mac and
  iPhone apps each carry one copy; italics roughly double it and Daze can skip them.
- **"Unlike SF":** my judgment from a side-by-side browser rendering.

## Each finalist

Specimen links open with sample text filled in; it can be edited on the page. "Used by" means the
font was found in that site's live CSS on the research date (marketing sites, not the apps), unless
noted.

**Figtree.** Friendly geometric: round bowls, plain shapes, nothing to notice. Strengths: narrow,
tiny, clear figures, `ss02` separates I, l and 0, line height nearly SF's. Weaknesses: x-height 5%
under SF, so it looks a bit small at 10–11 pt (going up 0.5 pt costs most of the width gain); no
optical size; Latin only; 300 is the lightest weight. A
[stem rendering fault](https://github.com/google/fonts/issues/7594) was fixed in version 2.001, so
take the files from google/fonts, not the 2023 release in the designer's repository.
Used by [Wispr Flow](https://wisprflow.ai), [Braindrop](https://braindrop.app),
[Shotsy](https://shotsyapp.com).
[Specimen](https://fonts.google.com/specimen/Figtree?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**DM Sans.** Low-contrast geometric, a shade crisper than Figtree. Strengths: opens up at small
sizes, weights from 100 to 1000. Weaknesses: 1.30 line height (14.3 pt at 11 pt, over
`Theme.Event.textLine` of 14); with tabular figures "Wed 13" looked slightly tight; the
[repository](https://github.com/googlefonts/dm-fonts) is archived. Used by
[PostHog](https://posthog.com), [Zenchef](https://www.zenchef.com).
[Specimen](https://fonts.google.com/specimen/DM+Sans?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Instrument Sans.** A neat grotesque with some snap. Strengths: narrow, a width axis that could
condense text in thin blocks, a raised colon through `case`. Weaknesses: cooler than the icon;
stops at Bold; no commits since 2023. Used by [Instrument](https://www.instrument.com), its
commissioner. [Specimen](https://fonts.google.com/specimen/Instrument+Sans?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Plus Jakarta Sans.** Geometric with a tall x-height and more personality. Strengths: the most
text per point of x-height here. Weaknesses: at 12 pt with tabular figures, the space before a 1
nearly closed ("Wed 13" read as "Wed13"), which is a real problem for a calendar; a few showy
shapes. Used by [Vimcal](https://www.vimcal.com), a calendar app.
[Specimen](https://fonts.google.com/specimen/Plus+Jakarta+Sans?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Hanken Grotesk.** A soft, classic grotesque. Strengths: calm, narrow, active. Weaknesses: the
closest of these to anonymous; smallest x-height; 1.30 line height; Greek added upstream in 2026
may not be in the Google Fonts build. Used by
[Notionology](https://fontsinuse.com/uses/79549/notionology) (identity, per Fonts In Use) and
[its foundry](https://hanken.co).
[Specimen](https://fonts.google.com/specimen/Hanken+Grotesk?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

**Google Sans Flex.** Technically the best: optical size, a roundness axis, raised colons.
Weaknesses: it reads as Google, which trades one borrowed identity for another; wider than SF;
3.9 MB. The name is a [Google trademark](https://github.com/googlefonts/googlesans-flex/blob/main/TRADEMARKS.txt);
using the font is fine, implying a link with Google is not. Used by
[Google Design](https://design.google)'s site; the Google Sans family it belongs to is
[Google's product type](https://design.google/library/google-sans-flex-font).
[Specimen](https://fonts.google.com/specimen/Google+Sans+Flex?preview.text=Team%20standup%2009%3A30%20%E2%80%93%2010%3A00%20%C2%B7%20Wed%2013%20%C2%B7%20December%202026)

## Ruled out

| Face | Reason |
|---|---|
| Inter | An SF stand-in; wider |
| Geist | Reads as a developer-tool SF |
| Public Sans | Neutral by design; changes little |
| Source Sans 3 | Anonymous, very long descenders; Reserved Font Name "Source" |
| IBM Plex Sans | Carries IBM's engineered character; Reserved Font Name "Plex" |
| Albert Sans | Close to Figtree, but wider |
| Schibsted Grotesk | Newspaper voice, sharper than the icon; wide |
| Onest | Another clean UI neutral |
| Mona Sans, Hubot Sans | GitHub's identity, tall line metrics; Reserved Font Names "Mona", "Hubot" |
| Red Hat Text | Corporate identity; stops at Bold, small x-height |
| Commissioner | Variable "flair" axes invite quirk; plain setting is anonymous |
| Work Sans | About 10% wider than the finalists |
| Manrope | Semi-mechanical shapes, no italic, tall ascent |
| Outfit, Urbanist | Display geometrics with small apertures or x-height |
| Lexend, Sora, Recursive | About 10% wider than the finalists |
| Nunito Sans | Soft but bland at text size; long descenders |
| Rubik | Rounded corners read as a game or toy; wide |
| Atkinson Hyperlegible Next | Deliberately unusual letterforms draw attention; repository archived |
| SN Pro | Narrow and pleasant, the nearest miss; small x-height, young, one app's house face |
| Fira Sans | Static files, dated Mozilla voice |
| Noto Sans, Open Sans | Wide and anonymous |
| Lato | Static files; Reserved Font Name "Lato" |
| Karla, Familjen Grotesk, Bricolage Grotesque | Quirky |
| Wix Madefor Text, Reddit Sans, Funnel Sans, Host Grotesk | Brand or newer faces with nothing over the finalists |
| Satoshi, General Sans, Switzer (Fontshare closed-source) | **License forbids it** |

## Licensing

- The OFL allows bundling in a commercial app and keeping the files in a public repository. Ship
  each font's `OFL.txt` with its copyright line, in the repository and in the app (an
  acknowledgments screen). The fonts stay OFL, not GPL.
  [OFL FAQ](https://openfontlicense.org/ofl-faq/) 1.2 and 1.20;
  [GNU calls it a free license](https://www.gnu.org/licenses/license-list.html#SILOFL).
- **Trap: "free for commercial use."** The
  [ITF Free Font License](https://www.fontshare.com/licenses/itf-ffl) 2.0 forbids putting the files
  on public servers or repositories, and forbids subsetting. Fontshare also hosts OFL fonts, so
  check per family.
- **Reserved Font Name:** none of the finalists has one. A subset or otherwise modified font is a
  Modified Version ([FAQ](https://openfontlicense.org/ofl-faq/) 2.6, 5.9): it stays OFL with the
  copyright notice, and if the original reserved a name, the modified font must be renamed.
- Not a font matter, but noticed: GPL code on the App Store is commonly held to conflict with
  Apple's terms. The sole copyright holder can ship their own code; before accepting outside
  contributions, consider a GPL section 7 store exception.

**Subsetting is not worth it** for Figtree (63 KB). It would only pay off for Google Sans Flex.

## One family or two

One. Daze has no reading text, and its only large text is the period title, day numbers and the
event title in the editor. Semibold and regular of one family already separate month from year. A
second face would add identity mostly where the UI is emptiest and risk the "quirky" line.

## Using it in SwiftUI

**Bundling.** Add the `.ttf` files and `OFL.txt` to the app target.

| Platform | Info.plist key | Value |
|---|---|---|
| macOS | [`ATSApplicationFontsPath`](https://developer.apple.com/documentation/bundleresources/information-property-list/atsapplicationfontspath) | Folder holding the fonts, relative to `Resources` |
| iOS | [`UIAppFonts`](https://developer.apple.com/documentation/bundleresources/information-property-list/uiappfonts) | Array of file names with extensions |

Daze uses `GENERATE_INFOPLIST_FILE`. These keys have no build setting that I know of, so add a small
`Info.plist` named by `INFOPLIST_FILE` (Xcode merges the two), outside the synchronized `Daze`
folder so it isn't also copied as a resource. Check where the files land in the built bundle.

**Names.** `Font.custom(_:size:relativeTo:)` scales with Dynamic Type on iOS
([Apple](https://developer.apple.com/documentation/swiftui/applying-custom-fonts-to-text)); macOS has
no Dynamic Type. A wrong name silently gives the system font. The PostScript name that Google Fonts
records for Figtree's default is `Figtree-Light`, and DM Sans's is `DMSans-9ptRegular`, so set the
weight explicitly and look at the result.

**Weights.** Tested on macOS 27 with an installed variable font: `.weight(_:)` on a custom font
picks a *named instance* (a missing Medium became Bold). Core Text sets any value on the axis:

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

Tested with `kCTFontNameAttribute` and another font: the axis value and `tnum` both took effect. `Font(CTFont)` does not scale by itself: on iOS pass the size through `@ScaledMetric` or
[`UIFontMetrics`](https://developer.apple.com/documentation/uikit/scaling-fonts-automatically).

**Figures.** `.monospacedDigit()` also works on a custom font that has `tnum` (tested). `case`,
`zero` and `ss02` go in the feature array above.

**What stays in SF.** Rendered on macOS 27 with a custom font set on a grouped `Form`:

| Takes the font | Stays in SF |
|---|---|
| `Text`, form row labels, section headers, `LabeledContent`, `TextField` | `DatePicker` field, `Picker` value, segmented control, push `Button("…")`, `Menu` label |

- A button whose label is `Text(…).font(…)`, or one with a custom `ButtonStyle`, does take it.
- Menus, context menus, alerts, confirmation dialogs, the menu bar, notifications and the window's
  own chrome stay in SF. On iOS, navigation titles need `UINavigationBarAppearance`.
- **How noticeable:** quiet in menus and alerts, which people read as the system. Obvious in the
  editor, where "Starts" would be in Figtree beside a date field in SF. Custom button styles fix the
  buttons; date fields and pickers stay mixed unless replaced, and that costs accessibility and
  keyboard behavior.

**Fallback.** Characters the font lacks come from SF. With Figtree, a Greek or Cyrillic title is
wholly SF, which is tidy enough. Vietnamese mixes within a word and is visible. CJK and emoji use
system fonts with any candidate.

**Also check.** Bold Text (`\.legibilityWeight`) won't thicken a custom font by itself
([HIG](https://developer.apple.com/design/human-interface-guidelines/typography#Using-custom-fonts)).

## Not verified

- No font file was downloaded or bundled. Nothing was rendered in SwiftUI with any candidate: line
  clipping, baselines, kerning, named instances and hinting are untested.
- Widths and looks come from Chromium, at one display scale, not on iOS or Windows.
- Feature tags come from repository sources, which can differ from the Google Fonts builds.
- `Font.custom` or Core Text lookup by the family name "Figtree", and the right
  `ATSApplicationFontsPath` value for this project.
- The control table is macOS only, from an offscreen render; iOS controls were not tested.
- Figtree on Windows: an open report of
  [nested components misdrawing in Office](https://github.com/erikdkennedy/figtree/issues/31).
