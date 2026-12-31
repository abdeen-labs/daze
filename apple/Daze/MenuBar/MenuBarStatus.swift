#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Active or imminent event with a joinable conference link.
    struct MenuBarCall: Equatable {
        let occurrence: OccurrenceView
        let conference: ConferenceView
    }

    /// Tracks upcoming occurrences and joinable calls for the menu bar. Sleeps between display
    /// transitions and stays idle when the item is hidden.
    @Observable
    final class MenuBarStatus {
        /// Visible occurrences for the menu bar; nil before the initial load completes.
        private(set) var occurrences: [OccurrenceView]?
        private(set) var call: MenuBarCall?
        /// Timestamp reflected by the current menu bar state.
        private(set) var now: Date
        /// Increment to trigger a reload, e.g. when the popover opens.
        var requests = 0

        init(now: Date = .now) { self.now = now }

        /// Inputs whose changes trigger a menu bar reload.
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
                // The engine bumps `alertsRevision` on every event mutation.
                alertsRevision = model.alertsRevision
                requests = status.requests
            }
        }

        /// Loads occurrences and updates `now` and `call` at each scheduled display transition
        /// until canceled.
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
            // Always fetch at least through tomorrow so events within the maximum lead time across
            // midnight are included.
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
