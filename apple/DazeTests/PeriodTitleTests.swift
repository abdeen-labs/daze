#if os(macOS)
    import SwiftUI
    import Testing

    @testable import Daze

    struct PeriodTitleTests {
        /// The parts of a title drawn as years.
        private func years(_ mode: ViewMode, _ day: Day, _ locale: String = "en_US") -> [String] {
            let context = DateContext.test(locale: locale)
            let title = mode.title(for: day, today: day - 730, in: context)
            let styled = PeriodTitle.styled(
                title, days: mode.period(containing: day, in: context), in: context)
            #expect(String(styled.characters) == title)
            return styled.runs.filter { $0.swiftUI.foregroundColor != nil }
                .map { String(styled[$0.range].characters) }
        }

        @Test func yearsAreSetApart() {
            #expect(years(.month, Day(year: 2027, month: 1, day: 13)) == ["2027"])
            #expect(years(.day, Day(year: 2027, month: 1, day: 13)) == ["2027"])
            #expect(years(.month, Day(year: 2027, month: 1, day: 13), "ja_JP") == ["2027年"])
        }

        @Test func shortTitlesKeepTheirPeriodApart() {
            let context = DateContext.test()
            let day = Day(year: 2026, month: 12, day: 30)
            func short(_ mode: ViewMode, _ day: Day) -> String {
                // The dash is set off by thin spaces.
                mode.shortTitle(for: day, in: context).replacing("\u{2009}", with: " ")
            }
            #expect(short(.day, day) == "Wed, Dec 30")
            #expect(short(.week, day) == "Dec 27 – Jan 2")
            #expect(short(.week, day - 14) == "Dec 13 – 19")
            #expect(short(.month, day) == "Dec 2026")
        }

        @Test func aWeekAcrossTwoYearsHasBoth() {
            #expect(years(.week, Day(year: 2026, month: 12, day: 30)) == ["2026", "2027"])
        }
    }
#endif
