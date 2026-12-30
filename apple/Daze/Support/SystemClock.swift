import Foundation

/// Tracks today's date and system date settings across day changes, clock adjustments, time zone
/// changes, and locale updates.
@Observable
final class SystemClock {
    private(set) var today: Day
    private(set) var context: DateContext

    /// Called on the main actor after the date, clock, time zone, or locale changes.
    @ObservationIgnored var onChange: (_ zoneChanged: Bool) -> Void = { _ in }
    @ObservationIgnored private let fixedNow: Date?
    @ObservationIgnored private var observers: [Task<Void, Never>] = []

    /// `now` and `context` are fixed only in previews and tests.
    init(now: Date? = nil, context: DateContext = .current) {
        self.context = context
        fixedNow = now
        today = context.day(at: now ?? .now)
    }

    /// Returns the current time, or the fixed timestamp in previews and tests.
    func now(_ date: Date = .now) -> Date {
        fixedNow ?? date
    }

    func start() {
        guard observers.isEmpty else { return }
        let names: [Notification.Name] = [
            .NSCalendarDayChanged, .NSSystemClockDidChange, .NSSystemTimeZoneDidChange,
            NSLocale.currentLocaleDidChangeNotification,
        ]
        observers = names.map { name in
            Task { [weak self] in
                for await _ in NotificationCenter.default.notifications(named: name).map({ _ in }) {
                    self?.refresh()
                }
            }
        }
    }

    /// Refreshes state after returning from suspension when notifications may have been missed.
    func catchUp() {
        guard fixedNow == nil else { return }
        NSTimeZone.resetSystemTimeZone()
        let current = DateContext.current
        if current != context || current.day(at: .now) != today { refresh() }
    }

    private func refresh() {
        let previousZone = context.calendar.timeZone
        NSTimeZone.resetSystemTimeZone()
        context = .current
        today = context.day(at: .now)
        onChange(previousZone != context.calendar.timeZone)
    }

    isolated deinit {
        observers.forEach { $0.cancel() }
    }
}
