#if DEBUG
    import DazeFFI
    import Foundation

    /// An event in the sample engine, always in the device's own zone.
    nonisolated struct SampleEvent: Sendable {
        var id = ""
        var calendarID: String
        var title: String
        var notes: String?
        var location: String?
        var url: String?
        var isAllDay = false
        var start = Day(number: 0)
        /// Minutes after midnight, for timed events.
        var startMinute = 9 * 60
        /// Minutes for timed events; whole days times 1440 for all-day ones.
        var minutes = 60
        var repeats = RepeatView.none
        /// Dates of the series that were deleted or changed on their own.
        var excluded: Set<Day> = []
        /// Set on an occurrence that was changed apart from its series.
        var seriesID: String?
        var status = EventStatusView.confirmed
        var rsvp: RsvpView?
        var isFree = false
        var color: String?
        var alerts: [AlertSpecView]?
        var attendees: [AttendeeView] = []
        var conference: ConferenceView?
        var visibility = VisibilityView.default
        var type = EventTypeView.default
        var typeDetails: TypeDetailsView?
        var attachments: [AttachmentView] = []
        var replyComment: String?
        var isMeetingPending = false
        /// The calendar that a mirrored copy comes from.
        var mirroredFrom: String?

        init(_ calendarID: String, _ title: String) {
            self.calendarID = calendarID
            self.title = title
        }

        // MARK: Expansion

        /// The dates this event starts on, up to and including `last`.
        func startDays(through last: Day) -> [Day] {
            guard case .rule(let rule) = repeats else {
                return start <= last && !excluded.contains(start) ? [start] : []
            }
            var days: [Day] = []
            var count = 0
            var day = start
            while day <= last {
                if case .until(let date) = rule.end, day > Day(date) { break }
                if case .count(let limit) = rule.end, count >= Int(limit) { break }
                if matches(rule, day) {
                    count += 1
                    if !excluded.contains(day) { days.append(day) }
                }
                day = day + 1
            }
            return days
        }

        private func matches(_ rule: RepeatRuleView, _ day: Day) -> Bool {
            let interval = max(1, Int(rule.interval))
            let (first, this) = (start.components, day.components)
            let months = (this.year - first.year) * 12 + this.month - first.month
            switch rule.frequency {
            case .daily:
                return start.distance(to: day) % interval == 0
            case .weekly:
                let week = (start - (start.weekday - 1)).distance(to: day) / 7
                let weekdays =
                    rule.weekdays.isEmpty
                    ? [start.weekday] : rule.weekdays.map(\.calendarWeekday)
                return week % interval == 0 && weekdays.contains(day.weekday)
            case .monthly:
                guard months % interval == 0 else { return false }
                return rule.monthly == .dayOfMonth
                    ? this.day == first.day
                    : day.weekday == start.weekday && (this.day - 1) / 7 == (first.day - 1) / 7
            case .yearly:
                return months % (12 * interval) == 0 && this.day == first.day
            }
        }

        // MARK: Times

        func instants(on day: Day, in context: DateContext) -> Range<Int64> {
            if isAllDay {
                return context.instants(in: day..<day + max(1, minutes / 1440))
            }
            let start = context.date(on: day, hour: startMinute / 60, minute: startMinute % 60).ms
            return start..<start + Int64(minutes) * 60_000
        }

        func time(on day: Day, in context: DateContext) -> EventTimeView {
            if isAllDay {
                return .allDay(
                    start: day.localDate, end: (day + max(1, minutes / 1440)).localDate)
            }
            let instants = instants(on: day, in: context)
            return .timed(
                start: context.localDateTime(ms: instants.lowerBound), startZone: context.zone,
                end: context.localDateTime(ms: instants.upperBound), endZone: context.zone)
        }

        // MARK: Changes

        mutating func apply(_ draft: EventDraft, in context: DateContext) throws {
            calendarID = draft.calendarId
            title = draft.title
            notes = draft.notes
            location = draft.location
            url = draft.url
            alerts = draft.alerts
            isFree = draft.availability == .free
            color = draft.color
            visibility = draft.visibility ?? visibility
            if case .custom = draft.repeat {} else { repeats = draft.repeat }
            switch draft.time {
            case .allDay(let first, let end):
                isAllDay = true
                start = Day(first)
                minutes = start.distance(to: Day(end)) * 1440
            case .timed(let first, _, let end, _):
                isAllDay = false
                start = Day(LocalDate(year: first.year, month: first.month, day: first.day))
                startMinute = Int(first.hour * 60 + first.minute)
                let last = Day(LocalDate(year: end.year, month: end.month, day: end.day))
                minutes =
                    start.distance(to: last) * 1440 + Int(end.hour * 60 + end.minute) - startMinute
            }
            if minutes < (isAllDay ? 1440 : 0) {
                throw DazeError.InvalidInput(message: "ends before it starts", field: .time)
            }
        }

        mutating func shift(start startDelta: Int, end endDelta: Int) throws {
            guard minutes + endDelta - startDelta >= (isAllDay ? 1440 : 0) else {
                throw DazeError.InvalidInput(message: "ends before it starts", field: .time)
            }
            minutes += endDelta - startDelta
            if isAllDay {
                start = start + startDelta / 1440
                return
            }
            let total = startMinute + startDelta
            let days = Int((Double(total) / 1440).rounded(.down))
            start = start + days
            startMinute = total - days * 1440
        }

        /// Ends a series on the day before `day`.
        mutating func end(before day: Day) {
            guard case .rule(var rule) = repeats else { return }
            rule.end = .until(date: (day - 1).localDate)
            repeats = .rule(rule: rule)
        }
    }

    // MARK: - Reading and changing the state

    nonisolated extension SampleEngine.State {
        func calendarIndex(_ id: String) throws -> Int {
            guard let index = calendars.firstIndex(where: { $0.id == id }) else {
                throw DazeError.NotFound(message: id)
            }
            return index
        }

        func event(_ id: String) throws -> SampleEvent {
            let known = events.first { $0.id == id } ?? mirroredEvents.first { $0.id == id }
            guard let event = known else {
                throw DazeError.NotFound(message: id)
            }
            return event
        }

        func editableIndex(_ id: String) throws -> Int {
            guard let index = events.firstIndex(where: { $0.id == id }) else {
                throw DazeError.NotFound(message: id)
            }
            let calendar = calendars[try calendarIndex(events[index].calendarID)]
            guard calendar.capabilities.editEvents else {
                throw DazeError.ReadOnly(message: calendar.name)
            }
            return index
        }

        /// Changes an occurrence, splitting its series when the scope calls for it. Returns
        /// the ID of the event that was changed.
        mutating func replace(
            _ id: String, on day: Day, scope: EditScope,
            _ change: (inout SampleEvent) throws -> Void
        ) throws -> String {
            let index = try editableIndex(id)
            guard events[index].repeats != .none, scope != .allEvents else {
                try change(&events[index])
                return id
            }
            var part = events[index]
            part.start = day
            part.excluded = []
            part.id = makeID("event")
            if scope == .thisEvent {
                part.repeats = .none
                part.seriesID = id
                try change(&part)
                events[index].excluded.insert(day)
            } else {
                try change(&part)
                events[index].end(before: day)
            }
            events.append(part)
            return part.id
        }

        func occurrence(_ event: SampleEvent, on day: Day) -> OccurrenceView? {
            guard let calendar = calendars.first(where: { $0.id == event.calendarID }) else {
                return nil
            }
            let instants = event.instants(on: day, in: context)
            var allDay: AllDayDates?
            if case .allDay(let start, let end) = event.time(on: day, in: context) {
                allDay = AllDayDates(start: start, end: end)
            }
            return OccurrenceView(
                id: "\(event.id)/\(day.key)", eventId: event.id,
                seriesId: event.repeats != .none ? event.id : event.seriesID, key: day.key,
                calendarId: event.calendarID, title: event.title, location: event.location,
                color: event.color ?? calendar.color, startMs: instants.lowerBound,
                endMs: instants.upperBound, allDay: allDay, isRecurring: event.repeats != .none,
                isOverride: event.seriesID != nil, status: event.status, isFree: event.isFree,
                rsvp: event.rsvp, hasGuests: !event.attendees.isEmpty,
                hasConference: event.conference != nil, hasNotes: event.notes != nil,
                isBirthday: event.type == .birthday,
                canEdit: calendar.capabilities.editEvents && event.mirroredFrom == nil)
        }

        func occurrences(in range: Range<Int64>, withHidden: Bool = false) -> [OccurrenceView] {
            let visible = Set(calendars.filter { withHidden || $0.visible }.map(\.id))
            let last = context.day(atMs: range.upperBound)
            return shownEvents.filter { visible.contains($0.calendarID) }
                .flatMap { event in
                    event.startDays(through: last).compactMap { occurrence(event, on: $0) }
                }
                .filter {
                    $0.startMs < range.upperBound && max($0.endMs, $0.startMs + 1) > range.lowerBound
                }
                .sorted { ($0.startMs, $0.id) < ($1.startMs, $1.id) }
        }

        func detail(_ event: SampleEvent, key: String) throws -> EventDetail {
            guard let day = Day(key: key), let occurrence = occurrence(event, on: day) else {
                throw DazeError.NotFound(message: key)
            }
            return EventDetail(
                eventId: event.id, seriesId: occurrence.seriesId, key: key,
                calendarId: event.calendarID, title: event.title, notes: event.notes,
                location: event.location, url: event.url, time: event.time(on: day, in: context),
                startMs: occurrence.startMs, endMs: occurrence.endMs, repeat: event.repeats,
                customAlerts: event.alerts, effectiveAlerts: alertSpecs(event),
                status: event.status, availability: event.isFree ? .free : .busy,
                visibility: event.visibility, eventType: event.type, color: event.color,
                organizer: event.attendees.first(where: \.isOrganizer), attendees: event.attendees,
                conference: event.conference, attachments: event.attachments, isRecurring: occurrence.isRecurring,
                isOverride: occurrence.isOverride, canEdit: occurrence.canEdit,
                seriesStart: seriesStart(event), mirroredFrom: event.mirroredFrom)
        }

        /// When the series an event belongs to begins.
        func seriesStart(_ event: SampleEvent) -> SeriesStartView? {
            let series = event.seriesID.flatMap { try? self.event($0) } ?? event
            guard series.repeats != .none else { return nil }
            return switch series.time(on: series.start, in: context) {
            case .allDay(let first, _): .allDay(date: first)
            case .timed(let start, let zone, _, _): .timed(start: start, zone: zone)
            }
        }

        /// The event's own alerts, else its calendar's, else the app's. The sample engine
        /// ignores rules.
        private func alertSpecs(_ event: SampleEvent) -> [AlertSpecView] {
            let calendar = calendars.first { $0.id == event.calendarID }
            if calendar?.muted == true { return [] }
            let defaults = calendar?.defaultAlerts ?? alertSettings.appDefaults
            return event.alerts ?? (event.isAllDay ? defaults.allDay : defaults.timed)
        }

        func alerts(endingAfter now: Int64, dueBefore limit: Int64) -> [AlertView] {
            // Alerts fire before their events, by 28 days at the most.
            let window = now..<limit + 29 * 86_400_000
            return occurrences(in: window, withHidden: true).flatMap { occurrence -> [AlertView] in
                guard let event = try? event(occurrence.eventId), let day = Day(key: occurrence.key)
                else { return [] }
                return alertSpecs(event).map { spec in
                    let fireAt: Int64
                    let suffix: String
                    switch spec {
                    case .before(let minutes):
                        fireAt = occurrence.startMs - Int64(minutes) * 60_000
                        suffix = "before-\(minutes)"
                    case .onDay(let daysBefore, let minute):
                        fireAt =
                            context.date(
                                on: day - Int(daysBefore), hour: Int(minute) / 60,
                                minute: Int(minute) % 60
                            ).ms
                        suffix = "day-\(daysBefore)-\(minute)"
                    }
                    return alert(
                        occurrence, id: "\(occurrence.id)/\(suffix)", fireAtMs: fireAt,
                        isSnooze: false)
                }
            }
        }

        /// A snoozed alert with its event's current details, or nil once the event is gone.
        func refreshed(_ snooze: AlertView) -> AlertView? {
            guard let event = try? event(snooze.eventId), let day = Day(key: snooze.key),
                event.startDays(through: day).contains(day),
                let occurrence = occurrence(event, on: day)
            else { return nil }
            return alert(occurrence, id: snooze.id, fireAtMs: snooze.fireAtMs, isSnooze: true)
        }

        func alert(
            _ occurrence: OccurrenceView, id: String, fireAtMs: Int64, isSnooze: Bool
        ) -> AlertView {
            let calendar = calendars.first { $0.id == occurrence.calendarId }
            let conference = events.first { $0.id == occurrence.eventId }?.conference
            return AlertView(
                id: id, fireAtMs: fireAtMs, eventId: occurrence.eventId, key: occurrence.key,
                calendarId: occurrence.calendarId, calendarName: calendar?.name ?? "",
                calendarColor: calendar?.color ?? occurrence.color, title: occurrence.title,
                location: occurrence.location, startMs: occurrence.startMs,
                endMs: occurrence.endMs, allDay: occurrence.allDay, conferenceUrl: conference?.url,
                isSnooze: isSnooze)
        }
    }

    // MARK: - Small conversions

    nonisolated extension Day {
        /// `yyyy-mm-dd`, which names an occurrence in the sample engine.
        var key: String {
            let parts = components
            return String(format: "%04d-%02d-%02d", parts.year, parts.month, parts.day)
        }

        init?(key: String) {
            let parts = key.split(separator: "-").compactMap { Int($0) }
            guard parts.count == 3 else { return nil }
            self.init(year: parts[0], month: parts[1], day: parts[2])
        }
    }

    nonisolated extension DateContext {
        var zone: String { calendar.timeZone.identifier }

        func localDateTime(ms: Int64) -> LocalDateTime {
            let parts = calendar.dateComponents(
                [.year, .month, .day, .hour, .minute], from: Date(ms: ms))
            return LocalDateTime(
                year: Int32(parts.year!), month: Int32(parts.month!), day: Int32(parts.day!),
                hour: Int32(parts.hour!), minute: Int32(parts.minute!))
        }
    }

    nonisolated extension WeekdayView {
        /// 1 is Sunday, as in `Calendar`.
        fileprivate var calendarWeekday: Int {
            switch self {
            case .sunday: 1
            case .monday: 2
            case .tuesday: 3
            case .wednesday: 4
            case .thursday: 5
            case .friday: 6
            case .saturday: 7
            }
        }
    }
#endif
