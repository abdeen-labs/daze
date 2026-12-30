#if os(macOS)
    import SwiftUI

    /// Period header title that renders the year in muted gray.
    struct PeriodTitle: View {
        let title: String
        /// Abbreviated fallback title used when horizontal space is constrained.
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

        /// Mutes locale-formatted year substrings in place to preserve locale word order and
        /// punctuation.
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
