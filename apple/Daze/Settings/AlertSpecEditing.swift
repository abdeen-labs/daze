import DazeFFI
import Foundation

/// The units a length of time is entered in.
nonisolated enum TimeUnit: CaseIterable, Hashable, Sendable {
    case minutes, hours, days, weeks

    var minutes: Int {
        switch self {
        case .minutes: 1
        case .hours: 60
        case .days: 1440
        case .weeks: 10080
        }
    }

    /// The largest unit that `minutes` is a whole number of.
    static func natural(for minutes: Int) -> TimeUnit {
        guard minutes > 0 else { return .minutes }
        return allCases.last { minutes.isMultiple(of: $0.minutes) } ?? .minutes
    }
}

/// The two ways an alert can be timed.
nonisolated enum AlertStyle: Hashable, Sendable {
    /// A length of time before the start, or at the start.
    case relative
    /// A number of days before, at a time of day.
    case dayAndTime

    /// What “Add Alert” tries, in order.
    fileprivate var suggestions: [AlertSpecView] {
        switch self {
        case .relative:
            [10, 30, 60, 5, 15, 120, 1440, 0, 2880, 10080].map { .before(minutes: $0) }
        case .dayAndTime:
            ([1, 0, 2, 7, 3, 14] + (4...UInt32(AlertRows.maxDays))).map {
                .onDay(daysBefore: $0, minuteOfDay: AlertRows.morning)
            }
        }
    }
}

/// The part of a relative alert that follows its number.
nonisolated enum RelativeForm: Hashable, Sendable {
    case atStart
    case before(TimeUnit)

    static let choices: [RelativeForm] = [.atStart] + TimeUnit.allCases.map(RelativeForm.before)
}

/// Which events a list of alerts is for.
nonisolated enum AlertListKind: Sendable {
    case timed, allDay
    /// A rule's alerts, which go to whichever events match.
    case any

    /// The styles “Add Alert” offers.
    var styles: [AlertStyle] {
        switch self {
        case .timed: [.relative]
        case .allDay: [.dayAndTime]
        case .any: [.relative, .dayAndTime]
        }
    }
}

/// A list of alerts being edited. It keeps every alert within the engine's limits and never
/// holds the same alert twice.
nonisolated struct AlertRows: Equatable, Sendable {
    /// The furthest ahead of an event the engine lets an alert be.
    static let maxDays = 28
    static let morning: UInt32 = 9 * 60

    struct Row: Identifiable, Equatable, Sendable {
        let id: Int
        fileprivate(set) var spec: AlertSpecView
        /// The unit the person is working in. 60 minutes stays “60 minutes” until they pick
        /// another unit.
        fileprivate(set) var unit: TimeUnit

        /// Nil for an alert on a day at a time.
        var form: RelativeForm? {
            switch spec {
            case .before(0): .atStart
            case .before: .before(unit)
            case .onDay: nil
            }
        }

        /// The number in front of the unit.
        var amount: Int {
            guard case .before(let minutes) = spec else { return 1 }
            return Int(minutes) / unit.minutes
        }
    }

    let kind: AlertListKind
    private(set) var rows: [Row] = []
    /// The alert the last change would have repeated, when that kept it from being made.
    private(set) var refused: AlertSpecView?
    private var nextID = 0

    init(_ specs: [AlertSpecView], kind: AlertListKind) {
        self.kind = kind
        replace(with: specs)
    }

    var specs: [AlertSpecView] { rows.map(\.spec) }

    /// Takes the stored alerts. Rows stay as they are when nothing changed, so the control
    /// being used keeps its focus.
    mutating func sync(with specs: [AlertSpecView]) {
        guard specs != self.specs else { return }
        refused = nil
        replace(with: specs)
    }

    private mutating func replace(with specs: [AlertSpecView]) {
        rows = []
        for spec in specs where !self.specs.contains(spec) { append(spec) }
    }

    private mutating func append(_ spec: AlertSpecView) {
        rows.append(Row(id: nextID, spec: spec, unit: Self.unit(for: spec)))
        nextID += 1
    }

    private static func unit(for spec: AlertSpecView) -> TimeUnit {
        guard case .before(let minutes) = spec else { return .minutes }
        return .natural(for: Int(minutes))
    }

    // MARK: Adding and removing

    /// Adds the first common alert that isn't in the list yet.
    mutating func add(_ style: AlertStyle) {
        refused = nil
        var spec = style.suggestions.first { !isTaken($0, except: nil) }
        if spec == nil, style == .relative {
            spec = (1...Self.maxAmount(of: .minutes)).lazy
                .map { Self.before($0, .minutes) }
                .first { !isTaken($0, except: nil) }
        }
        if let spec { append(spec) }
    }

    mutating func remove(_ id: Int) {
        refused = nil
        rows.removeAll { $0.id == id }
    }

    // MARK: Changing one alert

    /// The most of a unit that fits in the engine's limit.
    static func maxAmount(of unit: TimeUnit) -> Int {
        maxDays * 1440 / unit.minutes
    }

    /// Changes what follows the number. A result that is taken moves to the nearest free one.
    mutating func setForm(_ form: RelativeForm, of id: Int) {
        guard let index = index(of: id), let old = rows[index].form, old != form else { return }
        refused = nil
        switch form {
        case .atStart:
            set(.before(minutes: 0), at: index)
        case .before(let unit):
            // Keep the number the person sees. “At the start” doesn't have one.
            let current = old == .atStart ? (unit == .minutes ? 10 : 1) : rows[index].amount
            let most = Self.maxAmount(of: unit)
            let wanted = min(current, most)
            let free = (Array(wanted...most) + (1...wanted).reversed()).first {
                !isTaken(Self.before($0, unit), except: id)
            }
            guard let free else { return }
            rows[index].unit = unit
            rows[index].spec = Self.before(free, unit)
        }
    }

    /// Sets the number, kept between 1 and the limit. While the person is still typing, a
    /// number that can't be used is left for later instead: “1” may be about to become “15”.
    mutating func setAmount(_ amount: Int, of id: Int, isTyping: Bool = false) {
        guard let index = index(of: id), case .before(let unit) = rows[index].form else { return }
        refused = nil
        let range = 1...Self.maxAmount(of: unit)
        if isTyping {
            guard range.contains(amount), !isTaken(Self.before(amount, unit), except: id) else {
                return
            }
        }
        set(Self.before(min(max(amount, 1), range.upperBound), unit), at: index)
    }

    /// Moves the number up or down one, past any that are taken.
    mutating func step(_ id: Int, by direction: Int) {
        guard let index = index(of: id), case .before(let unit) = rows[index].form else { return }
        refused = nil
        var amount = rows[index].amount + direction
        while (1...Self.maxAmount(of: unit)).contains(amount) {
            let spec = Self.before(amount, unit)
            if !isTaken(spec, except: id) {
                rows[index].spec = spec
                return
            }
            amount += direction
        }
    }

    mutating func setDaysBefore(_ days: Int, of id: Int) {
        guard let index = index(of: id), case .onDay(_, let minute) = rows[index].spec else {
            return
        }
        refused = nil
        let days = UInt32(min(max(days, 0), Self.maxDays))
        set(.onDay(daysBefore: days, minuteOfDay: minute), at: index)
    }

    mutating func setMinuteOfDay(_ minute: Int, of id: Int) {
        guard let index = index(of: id), case .onDay(let days, _) = rows[index].spec else { return }
        refused = nil
        let minute = UInt32(min(max(minute, 0), 1439))
        set(.onDay(daysBefore: days, minuteOfDay: minute), at: index)
    }

    private func index(of id: Int) -> Int? {
        rows.firstIndex { $0.id == id }
    }

    private mutating func set(_ spec: AlertSpecView, at index: Int) {
        if isTaken(spec, except: rows[index].id) {
            refused = spec
        } else {
            rows[index].spec = spec
        }
    }

    private func isTaken(_ spec: AlertSpecView, except id: Int?) -> Bool {
        rows.contains { $0.id != id && $0.spec == spec }
    }

    private static func before(_ amount: Int, _ unit: TimeUnit) -> AlertSpecView {
        .before(minutes: UInt32(amount * unit.minutes))
    }
}
