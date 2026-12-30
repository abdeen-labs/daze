#if os(macOS)
    import SwiftUI

    /// The period at the top of the calendar, with the year lighter than the rest.
    struct PeriodTitle: View {
        let title: String
        /// For when there isn't the width for all of it.
        let shortTitle: String
        let days: Range<Day>
        let context: DateContext

        var body: some View {
            ViewThatFits(in: .horizontal) {
                text(title).fixedSize()
                text(shortTitle).minimumScaleFactor(0.65)
            }
            .font(Theme.Typeface.windowTitle)
            .lineLimit(1)
        }

        private func text(_ title: String) -> Text {
            Text(Self.styled(title, days: days, in: context))
        }

        /// Finds the years as the locale writes them, rather than building the title from
        /// parts, so its order and punctuation stay the locale's own.
        nonisolated static func styled(
            _ title: String, days: Range<Day>, in context: DateContext
        ) -> AttributedString {
            var text = AttributedString(title)
            let years = Set(
                [days.lowerBound, days.upperBound - 1].map {
                    context.format($0, context.style.year())
                })
            for year in years {
                for range in title.ranges(of: year) {
                    guard let range = Range(range, in: text) else { continue }
                    text[range].inlinePresentationIntent = nil
                    text[range].swiftUI.foregroundColor = .gray
                }
            }
            return text
        }
    }
#endif
