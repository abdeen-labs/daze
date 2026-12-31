import Foundation
import Testing

@testable import Daze

nonisolated struct TimeEntryTests {
    private static func typed(
        _ digits: String, replacing base: Int = 9 * 60, _ locale: String
    ) -> TimeEntry {
        var entry = TimeEntry(replacing: base, in: .test(locale: locale))
        for digit in digits { entry.take(digit.wholeNumberValue!) }
        return entry
    }

    private static let on24Hours: [(String, Int, String)] = [
        ("9", 540, "9"), ("93", 570, "9:3"), ("930", 570, "9:30"), ("0930", 570, "09:30"),
        ("130", 90, "1:30"), ("1300", 780, "13:00"), ("195", 1190, "19:5"),
        ("1959", 1199, "19:59"), ("25", 170, "2:5"), ("0005", 5, "00:05"),
    ]

    @Test(arguments: on24Hours)
    func readsDigitsAsA24HourClock(digits: String, minute: Int, text: String) {
        let entry = Self.typed(digits, "en_GB")
        #expect(entry.minute == minute)
        #expect(entry.text(in: .test(locale: "en_GB")) == text)
    }

    private static let on12Hours: [(String, Int, Int, String)] = [
        ("1", 540, 780, "1"), ("130", 540, 810, "1:30"), ("130", 120, 90, "1:30"), ("130", 900, 810, "1:30"),
        ("1200", 540, 720, "12:00"), ("1145", 1380, 1425, "11:45"),
    ]

    @Test(arguments: on12Hours)
    func picksTheNearerHalfOfTheDay(digits: String, base: Int, minute: Int, text: String) {
        let entry = Self.typed(digits, replacing: base, "en_US")
        #expect(entry.minute == minute)
        #expect(entry.text(in: .test(locale: "en_US")).hasPrefix(text))
        #expect(entry.text(in: .test(locale: "en_US")).hasSuffix(minute < 720 ? "AM" : "PM"))
    }

    @Test func theChosenHalfOfTheDayWins() {
        var entry = Self.typed("930", "en_US")
        entry.isEvening = true
        #expect(entry.minute == 21 * 60 + 30)
        entry = Self.typed("12", "en_US")
        entry.isEvening = false
        #expect(entry.minute == 0)
    }

    @Test func refusesDigitsThatNoTimeHas() {
        #expect(!Self.typed("9", "en_GB").canTake(7))
        #expect(Self.typed("1", "en_GB").canTake(7))
        #expect(!Self.typed("1", "en_US").canTake(7))
        #expect(Self.typed("246", "en_GB").minute == 2 * 60 + 46)
        #expect(!Self.typed("0", "en_US").canTake(0))
    }

    @Test(arguments: [("en_GB", 0...23), ("en_US", 1...12)])
    func everyTimeCanBeTypedInFull(locale: String, hours: ClosedRange<Int>) {
        for hour in hours {
            for minute in 0..<60 {
                let digits = String(format: "%02d%02d", hour, minute)
                let entry = Self.typed(digits, locale)
                #expect(entry.digits.count == 4 && entry.isComplete, "\(digits)")
                #expect(entry.minute % 720 == (hour * 60 + minute) % 720, "\(digits)")
            }
        }
    }

    @Test func isCompleteOnlyWhenNoDigitCanFollow() {
        #expect(Self.typed("930", "en_GB").isComplete)
        #expect(!Self.typed("130", "en_GB").isComplete)
        #expect(!Self.typed("93", "en_GB").isComplete)
    }

    @Test func deletesFromTheEndOfTheCurrentTime() {
        let context = DateContext.test(locale: "en_US")
        var entry = TimeEntry(editing: 15 * 60 + 45, in: context)
        #expect(entry.text(in: context) == context.timeOfDay(minute: 15 * 60 + 45))
        entry.deleteLast()
        #expect(entry.minute == 15 * 60 + 40)
        for _ in 0..<5 { entry.deleteLast() }
        #expect(entry.digits.isEmpty)
        #expect(entry.minute == 15 * 60 + 45)
    }
}
