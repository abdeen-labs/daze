import Foundation

/// Incremental digit-by-digit time-of-day entry state for the iOS time pad.
///
/// Parses digits left-to-right like `TimeText`: "930" resolves to 9:30, and "1300" transitions
/// through 1:30 before completing at 13:00.
nonisolated struct TimeEntry: Equatable, Sendable {
    private(set) var digits: [Int] = []
    /// Explicit AM/PM selection; when nil, resolves to the half-day nearest `base`.
    var isEvening: Bool?

    /// Original time (minutes since midnight) being replaced.
    private let base: Int
    private let uses24Hours: Bool

    init(replacing base: Int, in context: DateContext) {
        self.base = base
        uses24Hours = context.uses24Hours
    }

    /// Pre-populates digits from `base` so backspace edits from the trailing digit.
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

    /// Returns true if appending `digit` produces a valid time prefix.
    func canTake(_ digit: Int) -> Bool { split(digits + [digit]) != nil }

    mutating func take(_ digit: Int) {
        if canTake(digit) { digits.append(digit) }
    }

    mutating func deleteLast() { _ = digits.popLast() }

    /// True when no additional digit can be appended to the current entry.
    var isComplete: Bool { digits.count >= 3 && !(0...9).contains(where: canTake) }

    /// Resolved minutes since midnight. Single-digit minutes represent tens (e.g., "9:3" -> 9:30).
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

    /// Formats the entered digits using the locale separator and AM/PM conventions of `context`.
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

    /// Splits `digits` into valid hour and minute groups, or returns nil if invalid.
    private func split(_ digits: [Int]) -> (hour: [Int], minute: [Int])? {
        func isHour(_ pair: ArraySlice<Int>) -> Bool {
            (uses24Hours ? 0...23 : 1...12).contains(pair.reduce(0) { $0 * 10 + $1 })
        }
        guard digits.count > 1 else { return (digits, []) }
        let isPair = isHour(digits.prefix(2))
        // Allow a single-digit non-zero hour followed by a valid tens-of-minutes digit.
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
