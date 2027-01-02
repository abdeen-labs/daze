import DazeFFI
import Foundation

/// View model for the event editor and its cross-field rules.
///
/// `draft` is what gets saved. Unchanged fields are returned verbatim so the engine can
/// distinguish untouched repeat rules or times from edited ones.
@Observable
final class EventForm: RepeatEditing {
    /// Form field that displays a validation or save error.
    nonisolated enum Field: Hashable, Sendable {
        case time, repeats, url, alerts, guests, attachments
        /// Banner error shown at the top of the form.
        case form
    }

    enum AlertChoice: Hashable, Sendable {
        /// Use the calendar's default alert rules.
        case standard
        case none
        case custom
    }

    struct AlertRow: Identifiable, Equatable, Sendable {
        let id: Int
        var spec: AlertSpecView
    }

    /// An attendee other than the current user and the organizer.
    struct Guest: Identifiable, Equatable, Sendable {
        /// Lowercased email address, matching Google's guest key.
        var id: String
        var view: AttendeeView
    }

    /// Additional loaded metadata for an existing event beyond `EventDraft`.
    struct Existing: Sendable {
        var detail: EventDetail
        var more: EventMoreView
        /// Whether edits to this event notify other attendees.
        var reachesOthers = true
    }

    private struct TimedSpan: Equatable {
        var start: WallTime
        var end: WallTime
    }

    let original: EventDraft
    /// True for existing recurring events, which require an edit scope on save.
    let isRecurring: Bool
    let context: DateContext
    private let calendars: [CalendarView]
    let originalRepeat: RepeatState
    let originalStartDay: Day

    var title: String
    var location: String
    var url: String
    var notes: String
    var availability: AvailabilityView
    var calendarID: String

    var visibility: VisibilityView

    /// Current user and organizer entries, which cannot be removed.
    let fixedGuests: [AttendeeView]
    private(set) var guests: [Guest]
    var newGuest = "" { didSet { if newGuest != oldValue { guestProblem = nil } } }
    /// True when editing an invitation that only the organizer can change for everyone.
    let changesStayPrivate: Bool
    /// True if the event has a conference link or will create one on save.
    var hasMeeting: Bool
    /// Display label of an existing conference link, if any.
    let meetingLabel: String?
    var attachments: AttachmentEdits
    /// Event type, selectable only when creating a new event.
    var kind: EventTypeView
    var kindSettings: KindSettings
    private var guestProblem: String?
    private let originalGuests: [Guest]
    private let hadMeeting: Bool
    private let originalKindSettings: KindSettings

    private(set) var isAllDay: Bool
    /// Timed event start and end wall times, each interpreted in its respective time zone.
    private(set) var start: WallTime
    private(set) var end: WallTime
    /// Inclusive first and last days of an all-day event.
    private(set) var firstDay: Day
    private(set) var lastDay: Day
    /// Time zone identifiers; nil represents floating local time.
    private(set) var startZone: String?
    private(set) var endZone: String?
    /// Default duration in minutes when converting an all-day event to a timed event.
    @ObservationIgnored var defaultMinutes = 60
    /// Cached timed span saved before switching to all-day so toggling back restores it.
    @ObservationIgnored private var beforeAllDay: (span: TimedSpan, first: Day, last: Day)?

    var repeats: RepeatState
    var savedRepeat: RepeatView { original.repeat }
    var repeatProblem: String? { problem(in: .repeats) }

    func countName(_ count: Int) -> LocalizedStringResource {
        count == 1 ? LocalizedStringResource("event") : LocalizedStringResource("events")
    }

    /// Snapshot of alert settings used to restore state when canceling custom alert edits.
    struct AlertState: Equatable, Sendable {
        fileprivate let choice: AlertChoice
        fileprivate let rows: [AlertRow]
        fileprivate let wereConverted: Bool
    }

    private(set) var alertChoice: AlertChoice
    private(set) var alertRows: [AlertRow]
    /// True when alerts were automatically converted between all-day and timed formats.
    private(set) var alertsWereConverted = false
    /// Pre-conversion and post-conversion alert specs, enabling lossless round-tripping.
    @ObservationIgnored private var beforeConversion: (old: [AlertSpecView], new: [AlertSpecView])?
    @ObservationIgnored private var nextRowID = 0

    /// Set after a save attempt so deferred validation errors (such as URL) appear.
    private(set) var showsProblems = false
    private(set) var reveal = ProblemReveal<Field>()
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
        let isInvitation =
            everyone.contains(where: \.isSelf)
            && !everyone.contains { $0.isSelf && $0.isOrganizer }
        changesStayPrivate = isInvitation && existing?.reachesOthers == false
        attachments = AttachmentEdits(detail?.attachments ?? [])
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
            // Default times used if the event is switched from all-day to timed.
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

        let repeats = RepeatState(draft.repeat, start: first)
        self.repeats = repeats
        originalRepeat = repeats

        let specs = draft.alerts ?? []
        alertChoice = draft.alerts == nil ? .standard : specs.isEmpty ? .none : .custom
        alertRows = specs.enumerated().map { AlertRow(id: $0.offset, spec: $0.element) }
        nextRowID = specs.count
    }

    var isNew: Bool { original.eventId == nil }

    // MARK: Calendar

    /// Calendars available for this event.
    var availableCalendars: [CalendarView] {
        calendars.filter { $0.id == original.calendarId || $0.capabilities.editEvents }
    }

    /// The event and destination calendar for a pending move, or nil if the calendar hasn't changed.
    var pendingMove: PendingMove? {
        guard let id = original.eventId, let key = original.key, calendarID != original.calendarId
        else { return nil }
        return PendingMove(eventID: id, key: key, destinationID: calendarID)
    }

    nonisolated struct PendingMove: Hashable, Sendable {
        let eventID: String
        let key: String
        let destinationID: String
    }

    /// Nil until calendars load; in that case controls stay visible and the engine validates.
    private var capabilities: CalendarCapabilities? {
        calendars.first { $0.id == calendarID }?.capabilities
    }

    /// Whether alerts are muted on the selected calendar.
    var isCalendarMuted: Bool { calendars.first { $0.id == calendarID }?.muted == true }

    var showsAvailability: Bool { capabilities?.availability ?? true && savedKind.isOrdinary }
    var isReadOnly: Bool {
        calendars.first { $0.id == original.calendarId }?.capabilities.editEvents == false
    }

    // MARK: Guests, video call, attachments and kind

    // Only expose capabilities explicitly supported by the selected calendar.
    var showsGuests: Bool { capabilities?.guests == true && savedKind.isOrdinary }
    var showsMeeting: Bool { capabilities?.conference == true && savedKind.isOrdinary }
    var showsAttachments: Bool { capabilities?.attachments == true && savedKind.isOrdinary }
    var showsVisibility: Bool {
        // Google exposes working locations to anyone with calendar read access.
        capabilities?.visibility == true && savedKind != .workingLocation
            && savedKind != .birthday
    }
    /// Google retains "confidential" only for legacy events, so include it only when already set.
    var visibilities: [VisibilityView] {
        [.default, .public, .private]
            + (original.visibility == .confidential ? [.confidential] : [])
    }
    var canChooseKind: Bool { isNew && capabilities?.eventTypes == true }

    /// Effective event type, falling back to `.default` when the calendar does not support types.
    private var savedKind: EventTypeView { isNew && !canChooseKind ? .default : kind }

    /// True when a new conference link will be requested on save.
    var isMeetingNew: Bool { hasMeeting && !hadMeeting }

    /// True when guests are present or were removed.
    var hasGuests: Bool { !(guests.isEmpty && originalGuests.isEmpty && fixedGuests.isEmpty) }

    /// Validates and adds `newGuest` to the attendee list, returning true on success.
    @discardableResult
    func addGuest() -> Bool {
        guard let address = EmailAddress.checked(newGuest) else {
            guestProblem = String(localized: "Enter a valid email address.")
            return false
        }
        let id = address.lowercased()
        let isInvited =
            guests.contains { $0.id == id }
            || fixedGuests.contains { EmailAddress.areSame($0.email, address) }
        if !isInvited {
            // Preserve the existing attendee record and RSVP status if re-adding a removed guest.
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

    /// Extra fields to save beyond the draft. Unchanged or unsupported fields remain nil.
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
        if showsAttachments { extras.attachments = attachments.changed }
        if isNew || kindSettings != originalKindSettings {
            extras.details = kindSettings.details(for: savedKind)
        }
        return extras
    }

    // MARK: Time

    /// Event start date, used to generate contextual repeat presets.
    var startDay: Day { isAllDay ? firstDay : start.day }

    /// Shifts `start` while preserving event duration by adjusting `end` by the same delta.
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
            // An event ending at midnight belongs to the preceding day.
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

    /// True when start and end use different time zones.
    var hasTwoZones: Bool { startZone != endZone }

    /// Updates the start time zone without changing wall-clock time; also updates `endZone` unless
    /// already distinct.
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

    // MARK: Alerts

    var alertState: AlertState {
        get { AlertState(choice: alertChoice, rows: alertRows, wereConverted: alertsWereConverted) }
        set {
            alertChoice = newValue.choice
            alertRows = newValue.rows
            alertsWereConverted = newValue.wereConverted
        }
    }

    func setAlertChoice(_ choice: AlertChoice) {
        guard choice != alertChoice else { return }
        alertsWereConverted = false
        alertChoice = choice
        if choice == .custom, alertRows.isEmpty { addAlert() }
    }

    /// Replaces all alerts with a single `spec`.
    func setOnlyAlert(_ spec: AlertSpecView) {
        alertsWereConverted = false
        alertChoice = .custom
        guard alertRows.map(\.spec) != [spec] else { return }
        replaceRows(with: [spec])
    }

    func addAlert() {
        alertChoice = .custom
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
        // Deduplicate multiple intra-day alerts that collapse to the same all-day alert.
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

    /// Current `EventDraft` reflecting the form's edits.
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
        // Keep visibility nil when unchanged so the engine preserves the existing server value.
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
        draft != original || extras != EventExtras() || !newGuest.isEmpty || attachments.hasTyped
    }

    /// Valid edit scopes for saving. Changing recurrence or calendar requires updating multiple
    /// occurrences.
    var scopes: [EditScope] {
        isRepeatChanged || calendarID != original.calendarId
            ? [.thisAndFollowing, .allEvents] : [.thisEvent, .thisAndFollowing, .allEvents]
    }

    /// Validation or save error message for `field`, or nil.
    func problem(in field: Field) -> String? {
        // Keep displaying a save failure until the form payload changes.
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
            return String(localized: "End time is before start time.")
        case .time where isNew && isAllDay:
            switch savedKind {
            case .focusTime, .outOfOffice:
                return String(localized: "Start and end times are required for this event type.")
            case .workingLocation where lastDay != firstDay:
                return String(localized: "All-day working locations can only span one day.")
            default: return nil
            }
        case .guests: return showsGuests ? guestProblem : nil
        case .attachments: return showsAttachments ? attachments.problem : nil
        case .repeats:
            // For existing series, defer end-date validation to the engine because the first
            // occurrence may differ.
            guard !isRecurring, case .until(let last) = rule?.end, Day(last) < startDay else {
                return nil
            }
            return String(localized: "End date is before start date.")
        case .url where showsProblems:
            guard !url.isEmpty, url != original.url, WebLink.completed(url) == nil else {
                return nil
            }
            return String(localized: "Enter a valid URL.")
        default: return nil
        }
    }

    /// Checks the form before a save. Returns the first field that needs attention, or nil
    /// when the form can be saved.
    func checkForSaving() -> Field? {
        showsProblems = true
        // Commit any pending typed guest or attachment before validating.
        if showsGuests, !newGuest.isEmpty { addGuest() }
        if showsAttachments, attachments.hasTyped { attachments.add() }
        let invalid = [Field.time, .repeats, .guests, .url, .attachments]
            .first { localProblem(in: $0) != nil }
        if let invalid { reveal.show(invalid) }
        return invalid
    }

    func beginSaving() {
        isSaving = true
        failure = nil
    }

    /// Records a save failure and maps it to the relevant form field when possible.
    func saveFailed(_ error: any Error, scope: EditScope?) {
        isSaving = false
        let draft = draft
        var field = Field.form
        var message = UserNotice(error, during: .saveEvent).message
        if case DazeError.InvalidInput(_, let draftField) = error {
            if draftField == .attachments {
                field = .attachments
                message = AttachmentEdits.tooMany
            } else if draftField == .calendar {
                message = String(
                    localized: "“\(calendar?.name ?? "")” doesn’t support this event or its repeat rule.")
            } else if scope == .thisEvent, original.alerts != nil, draft.alerts == nil {
                field = .alerts
                message = String(
                    localized: "This series has custom alerts. Set alerts for this event or save to all events.")
            } else if isRepeatChanged, case .until(let last) = rule?.end, Day(last) < startDay {
                field = .repeats
                message = String(localized: "End date is before start date.")
            } else if draft.repeat != .none, scope != .thisEvent, isRecurring, !isRepeatChanged,
                draft.time != original.time
            {
                field = .repeats
                message = String(
                    localized: "This repeat rule can’t move to the new date. Save to this event only or choose a new rule.")
            } else if !isAllDay, hasTwoZones {
                field = .time
                message = String(localized: "End time is before start time.")
            }
        }
        failure = (field, message, draft, extras)
        reveal.show(field)
    }
}
