import DazeFFI
import Foundation

/// What the event editor edits, and the rules between its fields. It has no views in it.
///
/// `draft` is what gets saved. Anything the person didn't change goes back exactly as it
/// came, so the engine can tell an untouched repeat rule or time from an edited one.
@Observable
final class EventForm {
    /// Where a problem is shown.
    enum Field: Hashable, Sendable {
        case time, repeats, url, alerts, guests
        /// At the top of the form.
        case form
    }

    enum RepeatChoice: Hashable, Sendable {
        case never
        case preset(RepeatPreset)
        /// The rule in `customRule`.
        case custom
        /// The event's own rule, which the form can't show.
        case keep
    }

    enum AlertChoice: Hashable, Sendable {
        /// Follow the rules and the calendar's defaults.
        case standard
        case none
        case custom
    }

    struct AlertRow: Identifiable, Equatable, Sendable {
        let id: Int
        var spec: AlertSpecView
    }

    /// Someone invited apart from the person and the organizer.
    struct Guest: Identifiable, Equatable, Sendable {
        /// Their address, which is how Google tells guests apart.
        var id: String
        var view: AttendeeView
    }

    /// What an existing event has beyond its draft.
    struct Existing: Sendable {
        var detail: EventDetail
        var more: EventMoreView
    }

    private struct RepeatState: Equatable {
        var choice: RepeatChoice
        var rule: RepeatRuleView
        var end: RepeatEndView
    }

    private struct TimedSpan: Equatable {
        var start: WallTime
        var end: WallTime
    }

    let original: EventDraft
    /// The event repeats already, so saving needs a scope.
    let isRecurring: Bool
    let context: DateContext
    private let calendars: [CalendarView]
    private let originalRepeat: RepeatState
    private let originalStartDay: Day

    var title: String
    var location: String
    var url: String
    var notes: String
    var availability: AvailabilityView
    var calendarID: String

    var visibility: VisibilityView

    /// The person and the organizer, who can't be taken off the list here.
    let fixedGuests: [AttendeeView]
    private(set) var guests: [Guest]
    var newGuest = "" { didSet { if newGuest != oldValue { guestProblem = nil } } }
    /// Whether Google emails the guests when the event is saved.
    var notifiesGuests = true
    /// The event has a video call, or gets one when it is saved.
    var hasMeeting: Bool
    /// The name of the video call the event has already.
    let meetingLabel: String?
    let attachments: [AttachmentLink]
    /// Chosen for a new event only: one kind can't become another.
    var kind: EventTypeView
    var kindSettings: KindSettings
    private var guestProblem: String?
    private let originalGuests: [Guest]
    private let hadMeeting: Bool
    private let originalKindSettings: KindSettings

    private(set) var isAllDay: Bool
    /// The start and end of a timed event, each on its own zone's clock.
    private(set) var start: WallTime
    private(set) var end: WallTime
    /// The first and last dates of an all-day event, both inclusive.
    private(set) var firstDay: Day
    private(set) var lastDay: Day
    /// Nil is a floating time.
    private(set) var startZone: String?
    private(set) var endZone: String?
    /// How long an all-day event becomes when it gets a time.
    @ObservationIgnored var defaultMinutes = 60
    /// The dates an all-day event got from its times, so turning it back restores them.
    @ObservationIgnored private var beforeAllDay: (span: TimedSpan, first: Day, last: Day)?

    private var repeats: RepeatState

    private(set) var alertChoice: AlertChoice
    private(set) var alertRows: [AlertRow]
    /// Says that the alerts were changed to suit an all-day or a timed event.
    private(set) var alertsWereConverted = false
    /// The alerts from before a conversion, and what they became.
    @ObservationIgnored private var beforeConversion: (old: [AlertSpecView], new: [AlertSpecView])?
    @ObservationIgnored private var nextRowID = 0

    /// The person has tried to save, so problems in fields they may not have finished show.
    private(set) var showsProblems = false
    private(set) var isSaving = false
    private var failure: (field: Field, message: String, draft: EventDraft, extras: EventExtras)?

    init(
        draft: EventDraft, existing: Existing? = nil, isRecurring: Bool,
        calendars: [CalendarView], context: DateContext
    ) {
        original = draft
        self.isRecurring = isRecurring
        self.calendars = calendars
        self.context = context
        title = draft.title
        location = draft.location ?? ""
        url = draft.url ?? ""
        notes = draft.notes ?? ""
        availability = draft.availability
        calendarID = draft.calendarId
        visibility = draft.visibility ?? .default

        let detail = existing?.detail
        let everyone = detail?.attendees ?? []
        fixedGuests = everyone.filter { $0.isSelf || $0.isOrganizer }
        let guests = everyone.filter { !$0.isSelf && !$0.isOrganizer }.compactMap { guest in
            guest.email.map { Guest(id: $0.lowercased(), view: guest) }
        }
        self.guests = guests
        originalGuests = guests
        hadMeeting = detail?.conference != nil || existing?.more.isMeetingPending == true
        hasMeeting = hadMeeting
        meetingLabel = detail?.conference?.label
        attachments = AttachmentLink.links(to: detail?.attachments ?? [])
        kind = detail?.eventType ?? .default
        let settings = KindSettings(existing?.more.details)
        kindSettings = settings
        originalKindSettings = settings

        let deviceZone = context.calendar.timeZone.identifier
        let first: Day
        switch draft.time {
        case .allDay(let start, let afterLast):
            first = Day(start)
            isAllDay = true
            lastDay = max(first, Day(afterLast) - 1)
            // Used only once the event gets a time.
            self.start = WallTime(day: first, minuteOfDay: 9 * 60)
            self.end = WallTime(day: first, minuteOfDay: 9 * 60)
            startZone = deviceZone
            endZone = deviceZone
        case .timed(let start, let startZone, let end, let endZone):
            first = WallTime(start).day
            isAllDay = false
            lastDay = max(first, WallTime(end).day)
            self.start = WallTime(start)
            self.end = WallTime(end)
            self.startZone = startZone
            self.endZone = endZone
        }
        firstDay = first
        originalStartDay = first

        let weekly = RepeatPreset.weekly.rule()
        let repeats =
            switch draft.repeat {
            case .none: RepeatState(choice: .never, rule: weekly, end: .never)
            case .custom: RepeatState(choice: .keep, rule: weekly, end: .never)
            case .rule(let rule):
                RepeatState(
                    choice: RepeatPreset(matching: rule, start: first).map(RepeatChoice.preset)
                        ?? .custom,
                    rule: rule.normalized(start: first), end: rule.end)
            }
        self.repeats = repeats
        originalRepeat = repeats

        let specs = draft.alerts ?? []
        alertChoice = draft.alerts == nil ? .standard : specs.isEmpty ? .none : .custom
        alertRows = specs.enumerated().map { AlertRow(id: $0.offset, spec: $0.element) }
        nextRowID = specs.count
    }

    var isNew: Bool { original.eventId == nil }

    // MARK: Calendar

    /// The calendars the event can be in. An existing event can only move between calendars
    /// of the same kind, which is the engine's rule.
    var availableCalendars: [CalendarView] {
        let source = calendars.first { $0.id == original.calendarId }?.source
        return calendars.filter {
            $0.id == original.calendarId
                || $0.capabilities.editEvents && (isNew || $0.source == source)
        }
    }

    /// Nil until the calendars are known; then nothing is hidden and the engine decides.
    private var capabilities: CalendarCapabilities? {
        calendars.first { $0.id == calendarID }?.capabilities
    }

    var showsAvailability: Bool { capabilities?.availability ?? true && savedKind.isOrdinary }
    var isReadOnly: Bool {
        calendars.first { $0.id == original.calendarId }?.capabilities.editEvents == false
    }

    // MARK: Guests, video call and kind

    // These are only offered where the calendar is known to have them.
    var showsGuests: Bool { capabilities?.guests == true && savedKind.isOrdinary }
    var showsMeeting: Bool { capabilities?.conference == true && savedKind.isOrdinary }
    var showsVisibility: Bool {
        // Google shows a working location to everyone who may see the calendar.
        capabilities?.visibility == true && savedKind != .workingLocation
            && savedKind != .birthday
    }
    /// Google keeps “confidential” for old events, so it is only offered to one that has it.
    var visibilities: [VisibilityView] {
        [.default, .public, .private]
            + (original.visibility == .confidential ? [.confidential] : [])
    }
    var canChooseKind: Bool { isNew && capabilities?.eventTypes == true }

    /// The chosen kind, unless the chosen calendar has no kinds.
    private var savedKind: EventTypeView { isNew && !canChooseKind ? .default : kind }

    /// The video call is only asked for when the event is saved.
    var isMeetingNew: Bool { hasMeeting && !hadMeeting }

    /// There is someone Google could send an email to, or just was.
    var asksAboutEmails: Bool {
        showsGuests && !(guests.isEmpty && originalGuests.isEmpty)
    }

    /// Invites the typed address. Returns whether there was nothing wrong with it.
    @discardableResult
    func addGuest() -> Bool {
        guard let address = EmailAddress.checked(newGuest) else {
            guestProblem = String(
                localized: "Enter a full email address, such as name@example.com.")
            return false
        }
        let id = address.lowercased()
        let isInvited =
            guests.contains { $0.id == id }
            || fixedGuests.contains { EmailAddress.areSame($0.email, address) }
        if !isInvited {
            // Someone who was removed a moment ago comes back with their reply.
            let known = originalGuests.first { $0.id == id }
            guests.append(
                known
                    ?? Guest(
                        id: id,
                        view: AttendeeView(
                            name: nil, email: address, rsvp: .needsAction, isSelf: false,
                            isOrganizer: false, isOptional: false, isResource: false)))
        }
        newGuest = ""
        return true
    }

    func removeGuest(_ id: String) { guests.removeAll { $0.id == id } }

    func setGuest(_ id: String, isOptional: Bool) {
        guard let index = guests.firstIndex(where: { $0.id == id }) else { return }
        guests[index].view.isOptional = isOptional
    }

    /// What to save beyond the draft. What the person left alone, or the chosen calendar
    /// doesn't have, stays nil, which the engine takes as no change.
    var extras: EventExtras {
        var extras = EventExtras()
        func invitations(_ guests: [Guest]) -> [GuestInput] {
            guests.sorted { $0.id < $1.id }.compactMap { guest in
                guest.view.email.map {
                    GuestInput(
                        email: $0, name: guest.view.name, isOptional: guest.view.isOptional)
                }
            }
        }
        if showsGuests {
            let invited = invitations(guests)
            if invited != invitations(originalGuests) { extras.guests = invited }
        }
        if showsMeeting, hasMeeting != hadMeeting { extras.meeting = hasMeeting }
        if isNew || kindSettings != originalKindSettings {
            extras.details = kindSettings.details(for: savedKind)
        }
        if asksAboutEmails { extras.notifyGuests = notifiesGuests }
        return extras
    }

    // MARK: Time

    /// The date the event starts on, which names the repeat choices.
    var startDay: Day { isAllDay ? firstDay : start.day }

    /// Moves the start and takes the end along, so the event stays as long as it was.
    func setStart(_ time: WallTime) {
        end = end + (time - start)
        start = time
    }

    func setEnd(_ time: WallTime) { end = time }

    func setFirstDay(_ day: Day) {
        lastDay = lastDay + firstDay.distance(to: day)
        firstDay = day
    }

    func setLastDay(_ day: Day) { lastDay = day }

    func setAllDay(_ allDay: Bool) {
        guard allDay != isAllDay else { return }
        if allDay {
            firstDay = start.day
            // An event that ends at midnight doesn't reach into the next day.
            lastDay = max(start.day, (end + -1).day)
            beforeAllDay = (TimedSpan(start: start, end: end), firstDay, lastDay)
        } else if let before = beforeAllDay {
            start = before.span.start + before.first.distance(to: firstDay) * 1440
            end = before.span.end + before.last.distance(to: lastDay) * 1440
            if startZone == endZone, end < start {
                end = start + max(0, before.span.end - before.span.start)
            }
        } else {
            start = WallTime(day: firstDay, minuteOfDay: 9 * 60)
            end = WallTime(day: max(firstDay, lastDay), minuteOfDay: 9 * 60) + defaultMinutes
        }
        isAllDay = allDay
        convertAlerts()
    }

    /// The start and end are in different places, as for a flight.
    var hasTwoZones: Bool { startZone != endZone }

    /// Changes the zone and keeps the time on the clock. The end follows unless it has a
    /// zone of its own.
    func setStartZone(_ zone: String?) {
        if !hasTwoZones { endZone = zone }
        startZone = zone
    }

    func setEndZone(_ zone: String?) { endZone = zone }

    private var time: EventTimeView {
        if isAllDay {
            return .allDay(start: firstDay.localDate, end: (lastDay + 1).localDate)
        }
        return .timed(
            start: start.localDateTime, startZone: startZone, end: end.localDateTime,
            endZone: endZone)
    }

    // MARK: Repeat

    var repeatChoice: RepeatChoice {
        get { repeats.choice }
        set {
            guard newValue != repeats.choice else { return }
            // Custom starts from whatever was chosen before it.
            if newValue == .custom, case .preset(let preset) = repeats.choice {
                repeats.rule = preset.rule()
            }
            repeats.choice = newValue
        }
    }

    /// The event came with a rule the form can't show. This says it in words, or gives the
    /// rule itself when there are none.
    var keptRule: String? {
        guard case .custom(let text, let summary) = original.repeat else { return nil }
        return RepeatView.isWorded(summary) ? summary : text
    }

    /// The rule as chosen, or nil when there is none or it is kept as it is.
    var rule: RepeatRuleView? {
        var rule: RepeatRuleView
        switch repeats.choice {
        case .never, .keep: return nil
        case .preset(let preset): rule = preset.rule()
        case .custom: rule = repeats.rule
        }
        rule.end = repeats.end
        return rule.normalized(start: startDay)
    }

    var frequency: FrequencyView {
        get { repeats.rule.frequency }
        set { repeats.rule.frequency = newValue }
    }

    var interval: Int {
        get { Int(repeats.rule.interval) }
        set { repeats.rule.interval = UInt32(min(max(newValue, 1), 999)) }
    }

    var monthlyMode: MonthlyModeView {
        get { repeats.rule.monthly }
        set { repeats.rule.monthly = newValue }
    }

    func repeats(on weekday: WeekdayView) -> Bool {
        let chosen = repeats.rule.weekdays
        return chosen.isEmpty ? weekday == WeekdayView(of: startDay) : chosen.contains(weekday)
    }

    /// Adds or removes a weekday. The last one stays, because a weekly rule needs one.
    func setRepeats(_ on: Bool, on weekday: WeekdayView) {
        var chosen = WeekdayView.all.filter(repeats(on:))
        chosen.removeAll { $0 == weekday }
        if on { chosen.append(weekday) }
        guard !chosen.isEmpty else { return }
        // Only the start's own weekday is stored as none, so that it follows the start.
        chosen = WeekdayView.all.filter(chosen.contains)
        repeats.rule.weekdays = chosen == [WeekdayView(of: startDay)] ? [] : chosen
    }

    var repeatEnd: RepeatEndView {
        get { repeats.end }
        set { repeats.end = newValue }
    }

    /// A last date to suggest: a sensible number of repeats from the start.
    var suggestedLastDay: Day {
        let frequency = rule?.frequency ?? .weekly
        let months =
            switch frequency {
            case .daily: 1
            case .weekly: 3
            case .monthly: 12
            case .yearly: 60
            }
        return startDay.adding(months: months)
    }

    /// Whether the person chose another rule. A rule they left alone isn't changed by moving
    /// the event: the engine moves the rule along where the scope calls for it.
    var isRepeatChanged: Bool {
        guard repeats != originalRepeat else { return false }
        switch (repeats.choice, original.repeat) {
        case (.never, .none), (.keep, .custom): return false
        case (_, .rule(let old)): return rule != old.normalized(start: originalStartDay)
        default: return true
        }
    }

    private var repeatView: RepeatView {
        guard isRepeatChanged else { return original.repeat }
        return rule.map(RepeatView.rule) ?? .none
    }

    // MARK: Alerts

    func setAlertChoice(_ choice: AlertChoice) {
        guard choice != alertChoice else { return }
        alertsWereConverted = false
        alertChoice = choice
        if choice == .custom, alertRows.isEmpty { addAlert() }
    }

    func addAlert() {
        let used = Set(alertRows.map(\.spec))
        let choices: [AlertSpecView] =
            isAllDay
            ? [1, 0, 2, 7].map {
                .onDay(daysBefore: $0, minuteOfDay: AlertSpecView.defaultMinuteOfDay)
            }
            : [10, 30, 60, 1440, 5, 0].map { .before(minutes: $0) }
        appendRow(choices.first { !used.contains($0) } ?? choices[0])
    }

    func removeAlert(id: Int) {
        alertRows.removeAll { $0.id == id }
        alertsWereConverted = false
        if alertRows.isEmpty { alertChoice = .none }
    }

    func setAlert(id: Int, to spec: AlertSpecView) {
        guard let index = alertRows.firstIndex(where: { $0.id == id }) else { return }
        alertRows[index].spec = spec
        alertsWereConverted = false
    }

    private func appendRow(_ spec: AlertSpecView) {
        alertRows.append(AlertRow(id: nextRowID, spec: spec))
        nextRowID += 1
    }

    private func convertAlerts() {
        let old = alertRows.map(\.spec)
        guard !old.isEmpty else { return }
        if let before = beforeConversion, before.new == old {
            replaceRows(with: before.old)
            beforeConversion = nil
            alertsWereConverted = false
            return
        }
        // Several alerts within a day all become one on the day itself.
        var new: [AlertSpecView] = []
        for spec in old.map({ $0.converted(toAllDay: isAllDay) }) where !new.contains(spec) {
            new.append(spec)
        }
        guard new != old else { return }
        beforeConversion = (old, new)
        replaceRows(with: new)
        alertsWereConverted = alertChoice == .custom
    }

    private func replaceRows(with specs: [AlertSpecView]) {
        alertRows = []
        specs.forEach(appendRow)
    }

    private var alerts: [AlertSpecView]? {
        switch alertChoice {
        case .standard: nil
        case .none: []
        case .custom: alertRows.map(\.spec)
        }
    }

    // MARK: Saving

    /// The event as the form has it now.
    var draft: EventDraft {
        var draft = original
        draft.calendarId = calendarID
        draft.title = title
        draft.notes = Self.text(notes, original.notes)
        draft.location = Self.text(location, original.location)
        draft.url = Self.text(url, original.url)
        if draft.url != original.url, let text = draft.url {
            draft.url = WebLink.completed(text) ?? text
        }
        draft.time = time
        draft.repeat = repeatView
        draft.alerts = alerts
        draft.availability = showsAvailability ? availability : original.availability
        // Nil means the engine leaves it alone, which isn't the same as the default.
        if showsVisibility, visibility != original.visibility ?? .default {
            draft.visibility = visibility
        }
        if calendarID != original.calendarId, capabilities?.eventColors == false {
            draft.color = nil
        }
        return draft
    }

    private static func text(_ text: String, _ original: String?) -> String? {
        if text == original ?? "" { return original }
        return text.isEmpty ? nil : text
    }

    var isChanged: Bool {
        // Whether to email people says how to save, not what.
        var extras = extras
        extras.notifyGuests = true
        return draft != original || extras != EventExtras() || !newGuest.isEmpty
    }

    /// Which occurrences a save can apply to. One occurrence can't have a repeat rule or a
    /// calendar of its own.
    var scopes: [EditScope] {
        isRepeatChanged || calendarID != original.calendarId
            ? [.thisAndFollowing, .allEvents] : [.thisEvent, .thisAndFollowing, .allEvents]
    }

    /// What is wrong with a field, in words for the person, or nil.
    func problem(in field: Field) -> String? {
        // A failed save stays on show until the form changes.
        if let failure, failure.field == field, failure.draft == draft,
            failure.extras == extras
        {
            return failure.message
        }
        return localProblem(in: field)
    }

    private func localProblem(in field: Field) -> String? {
        switch field {
        case .time where isAllDay ? lastDay < firstDay : !hasTwoZones && end < start:
            return String(localized: "The event ends before it starts.")
        case .time where isNew && isAllDay:
            switch savedKind {
            case .focusTime, .outOfOffice:
                return String(localized: "This kind of event needs a start and end time.")
            case .workingLocation where lastDay != firstDay:
                return String(localized: "An all-day working location is for one day.")
            default: return nil
            }
        case .guests: return guestProblem
        case .repeats:
            // For a series, the edited occurrence isn't the first, so only the engine knows.
            guard !isRecurring, case .until(let last) = rule?.end, Day(last) < startDay else {
                return nil
            }
            return String(localized: "The last date is before the event starts.")
        case .url where showsProblems:
            guard !url.isEmpty, url != original.url, WebLink.completed(url) == nil else {
                return nil
            }
            return String(localized: "Enter a web address, such as https://example.com.")
        default: return nil
        }
    }

    /// Checks the form before a save. Returns the first field that needs attention, or nil
    /// when the form can be saved.
    func checkForSaving() -> Field? {
        showsProblems = true
        // An address that was typed but not added is meant as a guest.
        if showsGuests, !newGuest.isEmpty { addGuest() }
        return [Field.time, .repeats, .guests, .url].first { localProblem(in: $0) != nil }
    }

    func beginSaving() {
        isSaving = true
        failure = nil
    }

    /// Ends a save that failed and puts the error next to the field it is about, as far as
    /// the engine's error and the form's state tell.
    func saveFailed(_ error: any Error, scope: EditScope) {
        isSaving = false
        let draft = draft
        var field = Field.form
        var message = UserNotice(error, during: .saveEvent).message
        if case DazeError.InvalidInput = error {
            if scope == .thisEvent, original.alerts != nil, draft.alerts == nil {
                field = .alerts
                message = String(
                    localized: "This event’s series has its own alerts, so one event can’t go back to the default. Choose its alerts, or save the change to all events.")
            } else if isRepeatChanged, case .until(let last) = rule?.end, Day(last) < startDay {
                field = .repeats
                message = String(localized: "The last date is before the event starts.")
            } else if draft.repeat != .none, scope != .thisEvent, isRecurring, !isRepeatChanged,
                draft.time != original.time
            {
                field = .repeats
                message = String(
                    localized: "This repeat rule can’t move to the new date or time. Save the change to this event only, or choose another rule.")
            } else if !isAllDay, hasTwoZones {
                field = .time
                message = String(localized: "The event ends before it starts.")
            }
        }
        failure = (field, message, draft, extras)
    }
}
