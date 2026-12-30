#if os(macOS)
    import SwiftUI

    /// The period in the toolbar, with the year lighter than the rest.
    struct PeriodTitle: View {
        @Environment(\.appearsActive) private var appearsActive

        let title: String
        let days: Range<Day>
        let context: DateContext
        /// The most it can take. A toolbar never shrinks an item, and without a limit it would
        /// move the view picker to the overflow menu of a small window instead.
        let room: CGFloat

        nonisolated static func room(inWidth width: CGFloat) -> CGFloat {
            let words = leavesRoomForWords(inWidth: width) ? Theme.Toolbar.newEventWords : 0
            return min(
                max(width - Theme.Toolbar.controlsWidth - words, Theme.Toolbar.titleWidth.lowerBound),
                Theme.Toolbar.titleWidth.upperBound)
        }

        /// Whether the button for a new event can be in words. In a narrower window it is a
        /// symbol, so that the title comes first.
        nonisolated static func leavesRoomForWords(inWidth width: CGFloat) -> Bool {
            width >= Theme.Toolbar.wordsWidth
        }

        var body: some View {
            Text(Self.styled(title, days: days, in: context))
                .foregroundStyle(appearsActive ? .primary : .secondary)
                .lineLimit(1)
                .frame(maxWidth: room, alignment: .leading)
                .padding(.leading, Theme.Space.m)
                // The window's own title says the same.
                .accessibilityHidden(true)
        }

        /// Finds the years as the locale writes them, rather than building the title from
        /// parts, so its order and punctuation stay the locale's own.
        nonisolated static func styled(
            _ title: String, days: Range<Day>, in context: DateContext
        ) -> AttributedString {
            var text = AttributedString(title)
            text.font = Theme.Typeface.period
            let years = Set(
                [days.lowerBound, days.upperBound - 1].map {
                    context.format($0, context.style.year())
                })
            for year in years {
                for range in title.ranges(of: year) {
                    guard let range = Range(range, in: text) else { continue }
                    text[range].font = Theme.Typeface.periodYear
                    text[range].foregroundColor = .secondary
                }
            }
            return text
        }
    }
#endif
