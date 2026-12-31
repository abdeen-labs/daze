import Foundation

/// A time of day being typed on the iPhone's number pad, one digit at a time.
///
/// Digits fill in from the right, as `TimeText` reads them: "930" is 9:30, and "1300" passes
/// through 1:30 on its way to 13:00.
nonisolated struct TimeEntry: Equatable, Sendable {
    private(set) var digits: [Int] = []
    /// AM or PM as chosen on the pad. Until then, it is whichever is nearest `base`.
    var isEvening: Bool?

    /// Minutes after midnight of the time being replaced.
    private let base: Int
    private let uses24Hours: Bool

    init(replacing base: Int, in context: DateContext) {
        self.base = base
        uses24Hours = context.uses24Hours
    }

    /// Starts with the digits of the current time, so that deleting works from the end of it.
    init(editing base: Int, in context: DateContext) {
        self.init(replacing: base, in: context)
        let (hour, minute) = (base / 60, base % 60)
        if uses24Hours {
            digits = [hour / 10, hour % 10]
        } else {
            let hour = hour % 12 == 0 ? 12 : hour % 12
            digits = hour < 10 ? [hour] : [hour / 10, hour % 10]
            isEvening = base >= 720
        }
        digits += [minute / 10, minute % 10]
    }

    /// Whether `digit` can come next.
    func canTake(_ digit: Int) -> Bool { split(digits + [digit]) != nil }

    mutating func take(_ digit: Int) {
        if canTake(digit) { digits.append(digit) }
    }

    mutating func deleteLast() { _ = digits.popLast() }

    /// Whether the time is finished, so that another digit would start a new one.
    var isComplete: Bool { digits.count >= 3 && !(0...9).contains(where: canTake) }

    /// Minutes after midnight. A minute with one digit counts in tens: "9:3" is 9:30.
    var minute: Int {
        guard !digits.isEmpty, let (hours, minutes) = split(digits) else { return base }
        let hour = hours.reduce(0) { $0 * 10 + $1 }
        let minute = minutes.count == 1 ? minutes[0] * 10 : minutes.reduce(0) { $0 * 10 + $1 }
        if uses24Hours { return hour * 60 + minute }
        guard let isEvening else {
            return TimeText.nearest(hour: hour, minute: minute, to: base)
        }
        return (hour % 12 + (isEvening ? 12 : 0)) * 60 + minute
    }

    /// The digits so far, written as `context` writes a time.
    func text(in context: DateContext) -> String {
        let whole = context.timeOfDay(minute: minute)
        guard let (hours, minutes) = split(digits),
            let first = whole.firstIndex(where: \.isNumber),
            let last = whole.lastIndex(where: \.isNumber)
        else { return whole }
        func written(_ digits: [Int]) -> String {
            let style = IntegerFormatStyle<Int>.number.locale(context.calendar.locale ?? .current)
            return digits.map { $0.formatted(style) }.joined()
        }
        let separator = whole[first...last].drop(while: \.isNumber).prefix { !$0.isNumber }
        let typed = written(hours) + (minutes.isEmpty ? "" : separator + written(minutes))
        return whole.replacingCharacters(in: first...last, with: typed)
    }

    /// Splits digits into hour and minute, or returns nil if no time starts with them.
    private func split(_ digits: [Int]) -> (hour: [Int], minute: [Int])? {
        func isHour(_ pair: ArraySlice<Int>) -> Bool {
            (uses24Hours ? 0...23 : 1...12).contains(pair.reduce(0) { $0 * 10 + $1 })
        }
        guard digits.count > 1 else { return (digits, []) }
        let isPair = isHour(digits.prefix(2))
        // One digit for the hour, unless it is a zero.
        let isSingle = digits[0] != 0 && digits[1] < 6
        switch digits.count {
        case 2 where isPair: return (digits, [])
        case 2 where isSingle, 3 where isSingle: return ([digits[0]], Array(digits.dropFirst()))
        case 3 where isPair && digits[2] < 6, 4 where isPair && digits[2] < 6:
            return (Array(digits.prefix(2)), Array(digits.dropFirst(2)))
        default: return nil
        }
    }
}
