#if os(macOS)
    import SwiftUI

    /// Period header title that renders the year in muted gray.
    struct PeriodTitle: View {
        let title: String
        /// Abbreviated fallback title used when horizontal space is constrained.
        let shortTitle: String
        let days: Range<Day>
        /// Representative days whose month names determine the minimum title width so adjacent
        /// toolbar buttons do not shift while scrolling.
        var months: [Day] = []
        let context: DateContext
        @State private var isHovered = false

        var body: some View {
            ViewThatFits(in: .horizontal) {
                row(title, .wide).fixedSize()
                row(shortTitle, .abbreviated).minimumScaleFactor(0.65)
            }
            .font(Theme.Typeface.windowTitle)
            .lineLimit(1)
            .onHover { isHovered = $0 }
        }

        private func row(_ title: String, _ month: Date.FormatStyle.Symbol.Month) -> some View {
            ZStack(alignment: .leading) {
                ForEach(months, id: \.self) { day in
                    row(Text(context.format(day, context.style.month(month).year())))
                }
                .hidden()
                row(Text(Self.styled(title, days: days, in: context)))
                    .contentTransition(.opacity)
                    .motion(Theme.Motion.slide, value: title)
            }
        }

        private func row(_ title: Text) -> some View {
            HStack(spacing: 9) {
                title
                Icon(.down).foregroundStyle(isHovered ? .dazeInk : .dazeMuted)
                    .animation(Theme.Motion.hover, value: isHovered)
            }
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
