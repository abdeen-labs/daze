import Foundation

/// Today's date and the system's date settings, kept current as midnight passes and as the
/// clock, time zone or region changes. Read `today` and `context` in a view and it updates.
@Observable
final class SystemClock {
    private(set) var today: Day
    private(set) var context: DateContext

    /// Called on the main actor after the date, clock, zone or locale changed.
    @ObservationIgnored var onChange: (_ zoneChanged: Bool) -> Void = { _ in }
    @ObservationIgnored private let fixedNow: Date?
    @ObservationIgnored private var observers: [Task<Void, Never>] = []

    /// `now` and `context` are fixed only in previews and tests.
    init(now: Date? = nil, context: DateContext = .current) {
        self.context = context
        fixedNow = now
        today = context.day(at: now ?? .now)
    }

    /// The current time. A view that follows the clock passes the date its `TimelineView`
    /// reports.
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

    /// Reads the clock again if anything it reports has changed. A suspended app misses the
    /// notifications.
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
