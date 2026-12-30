#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// A call that can be joined now.
    struct MenuBarCall: Equatable {
        let occurrence: OccurrenceView
        let conference: ConferenceView
    }

    /// The events behind the menu bar item and its panel. Wakes only when the item could look
    /// different, and never while it is out of the menu bar.
    @Observable
    final class MenuBarStatus {
        /// Events in the calendars the menu bar shows. Nil until they have loaded once.
        private(set) var occurrences: [OccurrenceView]?
        private(set) var call: MenuBarCall?
        /// The time the item currently reflects.
        private(set) var now: Date
        /// Incremented to load again, such as each time the panel opens.
        var requests = 0

        init(now: Date = .now) { self.now = now }

        /// Everything that needs a new load.
        struct Reload: Equatable {
            let isReady: Bool
            let options: MenuBarOptions
            let today: Day
            let context: DateContext
            let calendars: [CalendarView]
            let alertsRevision: Int
            let requests: Int

            init(_ model: AppModel, _ status: MenuBarStatus) {
                isReady = model.phase == .ready
                options = model.menuBar.options
                today = model.clock.today
                context = model.clock.context
                calendars = model.calendars
                // The engine reports every change to events as an alert change too.
                alertsRevision = model.alertsRevision
                requests = status.requests
            }
        }

        /// Loads the events, then keeps `now` and `call` current until canceled.
        func follow(_ model: AppModel) async {
            guard model.menuBar.options.isShown, model.phase == .ready else { return }
            await load(model)
            while !Task.isCancelled {
                await update(model)
                let next = MenuBarNextEvent.nextChange(
                    in: occurrences ?? [], nowMs: now.ms, options: model.menuBar.options,
                    context: model.clock.context)
                guard let next else { return }
                try? await Task.sleep(
                    for: .milliseconds(next - model.clock.now().ms), tolerance: .milliseconds(500))
            }
        }

        func load(_ model: AppModel) async {
            let options = model.menuBar.options
            let today = model.clock.today
            // Tomorrow is always included, because its first event can be less than the longest
            // lead away.
            let instants = model.clock.context.instants(in: today..<today + max(options.days, 2))
            // Keep the previous list on failure; the main window surfaces engine errors.
            guard
                let loaded = try? await model.engine.run({
                    try $0.occurrences(startMs: instants.lowerBound, endMs: instants.upperBound)
                }), !Task.isCancelled
            else { return }
            occurrences = loaded.filter { !options.hiddenCalendars.contains($0.calendarId) }
        }

        func update(_ model: AppModel) async {
            now = model.clock.now()
            var found: MenuBarCall?
            for occurrence in MenuBarNextEvent.calls(in: occurrences ?? [], nowMs: now.ms) {
                let detail = try? await model.engine.run {
                    try $0.eventDetail(eventId: occurrence.eventId, key: occurrence.key)
                }
                guard let conference = detail?.conference, WebLink.url(conference.url) != nil
                else { continue }
                found = MenuBarCall(occurrence: occurrence, conference: conference)
                break
            }
            guard !Task.isCancelled else { return }
            if call != found { call = found }
        }
    }
#endif
