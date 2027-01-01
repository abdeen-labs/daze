#if DEBUG
    import DazeFFI
    import Foundation
    import Synchronization

    /// In-memory stand-in for the Rust engine, used for previews, tests, and `-DazeSampleData YES`.
    /// Calendar logic is simplified; production rules live in `daze-core`. Debug builds only.
    ///
    /// An address containing "fail" makes `subscribeLinkCalendar` report a network error.
    nonisolated final class SampleEngine: DazeEngineProtocol {
        struct State {
            var calendars: [CalendarView] = []
            var events: [SampleEvent] = []
            var settings = AppSettings(
                defaultCalendarId: nil, defaultCalendarIsChosen: false, defaultEventMinutes: 60)
            var alertSettings = AlertSettings(
                appDefaults: AlertDefaultsView(
                    timed: [.before(minutes: 10)],
                    allDay: [.onDay(daysBefore: 1, minuteOfDay: 9 * 60)]),
                rules: [])
            var finishedAlerts: Set<String> = []
            var snoozes: [AlertView] = []
            var google = SampleGoogle()
            var sync = SampleSync()
            var reminders = SampleReminders()
            var assistants = SampleAssistants()
            var mirroring = SampleMirroring()
            var merges: [MergeView] = []
            /// The events whose changes were emailed to others.
            var emailed: [String] = []
            var context: DateContext
            /// Fixed clock time used by tests and previews, if set.
            var now: Date?
            var nextID = 1

            mutating func makeID(_ prefix: String) -> String {
                defer { nextID += 1 }
                return "\(prefix)-new-\(nextID)"
            }
        }

        private let state: Mutex<State>
        private let listener = Mutex<(any EngineListener)?>(nil)
        let syncListener = Mutex<(any SyncStateListener)?>(nil)

        /// `alertsSoon` adds events with alerts due shortly after `today`. `withGoogle` adds two
        /// sample Google accounts, `withSync` adds a sample sync account with multiple devices,
        /// and `withReminders` adds sample reminder lists.
        init(
            empty: Bool = false, today fixedNow: Date? = nil, context: DateContext = .current,
            alertsSoon: Bool = false, withGoogle: Bool = false, withSync: Bool = false,
            withReminders: Bool = false
        ) {
            let today = fixedNow ?? .now
            var state = State(context: context, now: fixedNow)
            if !empty {
                state.fill(today: context.day(at: today))
                state.assistants.fill(now: today)
                state.mirroring.fill(now: today)
            }
            if withGoogle { state.fillGoogle(today: context.day(at: today)) }
            if withSync { state.fillSync(now: today) }
            if withReminders { state.reminders.fill(today: context.day(at: today), now: today) }
            if alertsSoon { state.addAlertsSoon(after: today) }
            self.state = Mutex(state)
        }

        // MARK: Plumbing

        func read<T>(_ body: (State) throws -> T) rethrows -> T {
            try state.withLock { try body($0) }
        }

        /// Applies a change and then tells the listener from another thread, as the real
        /// engine does.
        func change<T>(
            calendars: Bool = false, events: Bool = false, alerts: Bool = false,
            settings: Bool = false, reminders: Bool = false,
            _ body: (inout State) throws -> T
        ) rethrows -> T {
            let result = try state.withLock { try body(&$0) }
            let changes = ChangeSet(
                calendars: calendars, events: events, alerts: alerts, settings: settings,
                reminders: reminders)
            if let listener = listener.withLock({ $0 }) {
                DispatchQueue.global().async { listener.engineChanged(changes: changes) }
            }
            return result
        }

        func setListener(listener: any EngineListener) { self.listener.withLock { $0 = listener } }
        func clearListener() { listener.withLock { $0 = nil } }

        func setDeviceZone(zone: String) throws {
            change(events: true, alerts: true) { $0.context = .current }
        }

        // MARK: Settings

        func appSettings() throws -> AppSettings {
            read { state in
                var settings = state.settings
                settings.defaultCalendarId =
                    settings.defaultCalendarId
                    ?? state.calendars.first { $0.capabilities.editEvents }?.id
                return settings
            }
        }

        func setDefaultCalendar(calendarId: String?) throws {
            change(settings: true) {
                $0.settings.defaultCalendarId = calendarId
                $0.settings.defaultCalendarIsChosen = calendarId != nil
            }
        }

        func setDefaultEventMinutes(minutes: UInt32) throws {
            change(settings: true) { $0.settings.defaultEventMinutes = minutes }
        }

        // MARK: Calendars

        func calendars() throws -> [CalendarView] { read { $0.calendars } }

        func createLocalCalendar(name: String, color: String) throws -> CalendarView {
            guard !name.isEmpty else {
                throw DazeError.InvalidInput(message: "empty name", field: .general)
            }
            return change(calendars: true, settings: true) { state in
                let calendar = CalendarView.sample(
                    id: state.makeID("calendar"), source: .local, name: name, color: color)
                state.calendars.append(calendar)
                return calendar
            }
        }

        func updateCalendar(calendarId: String, patch: CalendarPatch) throws -> CalendarView {
            try change(calendars: true, events: true, alerts: true) { state in
                let index = try state.calendarIndex(calendarId)
                if let name = patch.name { state.calendars[index].name = name }
                if let color = patch.color { state.calendars[index].color = color }
                if let visible = patch.visible { state.calendars[index].visible = visible }
                if let muted = patch.muted { state.calendars[index].muted = muted }
                return state.calendars[index]
            }
        }

        func setCalendarDefaultAlerts(calendarId: String, defaults: AlertDefaultsView?) throws {
            try change(calendars: true, alerts: true) { state in
                state.calendars[try state.calendarIndex(calendarId)].defaultAlerts = defaults
            }
        }

        func deleteCalendar(calendarId: String) throws {
            try change(calendars: true, events: true, alerts: true, settings: true) { state in
                state.calendars.remove(at: try state.calendarIndex(calendarId))
                state.events.removeAll { $0.calendarID == calendarId }
                if state.settings.defaultCalendarId == calendarId {
                    state.settings.defaultCalendarId = nil
                    state.settings.defaultCalendarIsChosen = false
                }
            }
        }

        func reorderCalendars(calendarIds: [String]) throws {
            change(calendars: true) { state in
                state.calendars.sort {
                    (calendarIds.firstIndex(of: $0.id) ?? .max)
                        < (calendarIds.firstIndex(of: $1.id) ?? .max)
                }
            }
        }

        func subscribeLinkCalendar(url: String, name: String?, color: String) async throws
            -> CalendarView
        {
            try await Task.sleep(for: .seconds(1))
            guard let host = URL(string: url)?.host() else {
                throw DazeError.InvalidInput(message: "not a URL", field: .general)
            }
            if url.contains("fail") { throw DazeError.Network(message: "sample failure") }
            return change(calendars: true, events: true) { state in
                let calendar = CalendarView.sample(
                    id: state.makeID("calendar"), source: .link, name: name ?? host, color: color,
                    link: LinkStatus(
                        displayUrl: "https://\(host)", lastFetchedMs: Date.now.ms, lastError: nil))
                state.calendars.append(calendar)
                return calendar
            }
        }

        func refreshCalendar(calendarId: String) async throws {
            if refreshGoogleCalendar(calendarId) { return }
            try await Task.sleep(for: .milliseconds(600))
            try change(calendars: true) { state in
                let index = try state.calendarIndex(calendarId)
                state.calendars[index].link?.lastError = nil
                state.calendars[index].link?.lastFetchedMs = Date.now.ms
            }
        }

        func refreshDueCalendars() async throws -> UInt32 { 0 }

        // MARK: Occurrences

        func occurrences(startMs: Int64, endMs: Int64) throws -> [OccurrenceView] {
            read { $0.occurrences(in: startMs..<endMs) }
        }

        func searchEvents(query: String, nowMs: Int64, limit: UInt32) throws -> [OccurrenceView] {
            let words = query.split(whereSeparator: \.isWhitespace)
            guard !words.isEmpty else { return [] }
            return read { state in
                let year: Int64 = 365 * 86_400_000
                let matching = Set(
                    state.shownEvents.filter { event in
                        let guests = event.attendees.filter { !$0.isSelf && !$0.isResource }
                        let texts =
                            [event.title, event.location, event.notes]
                            + guests.flatMap { [$0.name, $0.email] }
                        return words.allSatisfy { word in
                            texts.contains { $0?.localizedStandardContains(word) == true }
                        }
                    }.map(\.id))
                let found = state.occurrences(in: nowMs - year..<nowMs + 2 * year)
                    .filter { matching.contains($0.eventId) }
                let isPast = { (occurrence: OccurrenceView) in
                    occurrence.endMs <= nowMs && occurrence.startMs < nowMs
                }
                // One result per event: its next occurrence, or else its latest.
                var seen: Set<String> = []
                let nearestFirst = found.filter { !isPast($0) } + found.filter(isPast).reversed()
                return Array(
                    nearestFirst.filter { seen.insert($0.eventId).inserted }.prefix(Int(limit)))
            }
        }

        func eventDetail(eventId: String, key: String) throws -> EventDetail {
            try read { try $0.detail($0.event(eventId), key: key) }
        }

        // MARK: Editing

        func draftForNewEvent(startMs: Int64, endMs: Int64, allDay: Bool) throws -> EventDraft {
            guard let calendarID = try appSettings().defaultCalendarId else {
                throw DazeError.NotFound(message: "no calendar accepts events")
            }
            return read { state in
                let context = state.context
                let time: EventTimeView =
                    allDay
                    ? .allDay(
                        start: context.day(atMs: startMs).localDate,
                        end: context.day(atMs: endMs).localDate)
                    : .timed(
                        start: context.localDateTime(ms: startMs), startZone: context.zone,
                        end: context.localDateTime(ms: endMs), endZone: context.zone)
                return EventDraft(
                    eventId: nil, key: nil, calendarId: calendarID, title: "", notes: nil,
                    location: nil, url: nil, time: time, repeat: .none, alerts: nil,
                    availability: allDay ? .free : .busy, color: nil, visibility: nil)
            }
        }

        func draftForEditing(eventId: String, key: String) throws -> EventDraft {
            try read { state in
                let event = try state.event(eventId)
                guard let day = Day(key: key) else { throw DazeError.NotFound(message: key) }
                return EventDraft(
                    eventId: eventId, key: key, calendarId: event.calendarID, title: event.title,
                    notes: event.notes, location: event.location, url: event.url,
                    time: event.time(on: day, in: state.context), repeat: event.repeats,
                    alerts: event.alerts, availability: event.isFree ? .free : .busy,
                    color: event.color, visibility: event.visibility,
                    seriesStart: state.seriesStart(event))
            }
        }

        func saveEvent(draft: EventDraft, scope: EditScope) throws -> String {
            try change(events: true, alerts: true) { state in
                let calendar = state.calendars[try state.calendarIndex(draft.calendarId)]
                guard calendar.capabilities.editEvents else {
                    throw DazeError.ReadOnly(message: calendar.name)
                }
                var edited = try draft.eventId.map(state.event) ?? SampleEvent(calendar.id, "")
                try edited.apply(draft, in: state.context)
                guard let id = draft.eventId, let day = draft.key.flatMap(Day.init(key:)) else {
                    edited.id = state.makeID("event")
                    state.events.append(edited)
                    return edited.id
                }
                return try state.replace(id, on: day, scope: scope) { event in
                    let isMaster = event.id == id
                    // An edit to every event keeps the series' first date, moved by as many
                    // days as this occurrence was.
                    if isMaster, event.repeats != .none {
                        edited.start = event.start + day.distance(to: edited.start)
                    }
                    let kept = (event.id, event.seriesID, event.repeats, event.excluded)
                    event = edited
                    (event.id, event.seriesID, event.excluded) = (kept.0, kept.1, kept.3)
                    if event.seriesID != nil { event.repeats = .none }
                }
            }
        }

        func shiftOccurrence(
            eventId: String, key: String, startDeltaMinutes: Int64, endDeltaMinutes: Int64,
            scope: EditScope, notifyGuests: Bool
        ) throws {
            try change(events: true, alerts: true) { state in
                guard let day = Day(key: key) else { throw DazeError.NotFound(message: key) }
                if notifyGuests { state.emailed.append(eventId) }
                _ = try state.replace(eventId, on: day, scope: scope) { event in
                    try event.shift(start: Int(startDeltaMinutes), end: Int(endDeltaMinutes))
                }
            }
        }

        func deleteEvent(eventId: String, key: String, scope: EditScope, notifyGuests: Bool) throws {
            try change(events: true, alerts: true) { state in
                if notifyGuests { state.emailed.append(eventId) }
                guard let day = Day(key: key) else { throw DazeError.NotFound(message: key) }
                let index = try state.editableIndex(eventId)
                let event = state.events[index]
                switch scope {
                case _ where event.repeats == .none, .allEvents:
                    state.events.removeAll { $0.id == eventId || $0.seriesID == eventId }
                case .thisEvent:
                    state.events[index].excluded.insert(day)
                case .thisAndFollowing:
                    state.events[index].end(before: day)
                    state.events.removeAll { $0.seriesID == eventId && $0.start >= day }
                }
            }
        }

        // MARK: Alert settings

        func alertSettings() throws -> AlertSettings { read { $0.alertSettings } }

        func setAppAlertDefaults(defaults: AlertDefaultsView) throws {
            change(alerts: true) { $0.alertSettings.appDefaults = defaults }
        }

        func saveAlertRule(rule: AlertRuleView) throws -> String {
            change(alerts: true) { state in
                if let index = state.alertSettings.rules.firstIndex(where: { $0.id == rule.id }) {
                    state.alertSettings.rules[index] = rule
                    return rule.id
                }
                var rule = rule
                rule.id = state.makeID("rule")
                state.alertSettings.rules.insert(rule, at: 0)
                return rule.id
            }
        }

        func deleteAlertRule(ruleId: String) throws {
            change(alerts: true) { $0.alertSettings.rules.removeAll { $0.id == ruleId } }
        }

        func reorderAlertRules(ruleIds: [String]) throws {
            change(alerts: true) { state in
                state.alertSettings.rules.sort {
                    (ruleIds.firstIndex(of: $0.id) ?? .max) < (ruleIds.firstIndex(of: $1.id) ?? .max)
                }
            }
        }

        // MARK: Alerts to deliver

        /// Includes overdue alerts until their event ends (an hour after a snooze at least),
        /// and those of hidden calendars.
        func pendingAlerts(fromMs: Int64, toMs: Int64, limit: UInt32) throws -> [AlertView] {
            read { state in
                let to = max(fromMs, toMs)
                let snoozes = state.snoozes.compactMap(state.refreshed).filter {
                    max($0.endMs, $0.fireAtMs + 3_600_000) > fromMs
                }
                return Array(
                    (state.alerts(endingAfter: fromMs, dueBefore: to) + snoozes)
                        .filter { $0.fireAtMs < to && !state.finishedAlerts.contains($0.id) }
                        .sorted { ($0.fireAtMs, $0.id) < ($1.fireAtMs, $1.id) }
                        .prefix(Int(limit)))
            }
        }

        func markAlertDelivered(alertId: String) throws -> Bool {
            state.withLock { $0.finishedAlerts.insert(alertId).inserted }
        }

        func dismissAlert(alertId: String) throws {
            change(alerts: true) { _ = $0.finishedAlerts.insert(alertId) }
        }

        func snoozeAlert(alertId: String, eventId: String, key: String, untilMs: Int64) throws {
            try change(alerts: true) { state in
                guard let day = Day(key: key),
                    let occurrence = state.occurrence(try state.event(eventId), on: day)
                else { throw DazeError.NotFound(message: key) }
                state.finishedAlerts.insert(alertId)
                state.snoozes.append(
                    state.alert(
                        occurrence, id: state.makeID("snooze"), fireAtMs: untilMs, isSnooze: true))
            }
        }
    }
#endif
