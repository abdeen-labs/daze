#if DEBUG
    import DazeFFI
    import Foundation

    /// Sample engine's Google state: accounts, sync status, sharing, and problems.
    nonisolated struct SampleGoogle: Sendable {
        /// What was asked of the engine, so tests can check it.
        enum Call: Equatable, Sendable {
            case setClientID(String)
            case beginSignIn(String?)
            case completeSignIn(String)
            case signOut(String, everywhere: Bool)
            case refreshAccount(String)
            case refreshCalendar(String)
            case createCalendar(account: String, name: String, color: String)
            case share(String, GranteeView, AccessRoleView, notify: Bool)
            case changeRule(String, String, AccessRoleView, notify: Bool)
            case removeRule(String, String)
            case resolveConflict(Int64, [FieldChoice])
            case resolveDeleted(Int64, restore: Bool)
            case retry(Int64)
            case discard(Int64)
            case save(EventExtras, EditScope)
            case reply(event: String, EditScope, RsvpView, comment: String?)
        }

        var accounts: [AccountView] = []
        var statuses: [SyncStatusView] = []
        var problems: [ProblemView] = []
        /// By calendar.
        var rules: [String: [SharingRuleView]] = [:]
        var calls: [Call] = []
        /// What the next call that changes something or uses the network fails with.
        var nextFailure: DazeError?
        /// Which account each unfinished sign-in is for, by its state.
        var signIns: [String: String?] = [:]
    }

    /// Plays the browser: agrees to everything at once and never opens anything.
    final class SampleSignInBrowser: SignInBrowser {
        func authenticate(at url: URL, callbackScheme: String) async throws -> URL {
            try? await Task.sleep(for: .seconds(1))
            guard !Task.isCancelled else { throw SignInBrowserError.canceled }
            return URL(string: "\(callbackScheme):/oauth2redirect?\(url.query() ?? "")&code=sample")!
        }
    }

    nonisolated extension SampleEngine {
        /// Changes the Google side behind the app's back, as a sync would.
        func updateGoogle(_ change: (inout SampleGoogle) -> Void) {
            self.change(calendars: true, events: true) { change(&$0.google) }
        }

        var googleCalls: [SampleGoogle.Call] { read { $0.google.calls } }

        /// Notes a call, and fails it if that was arranged.
        private func note(_ call: SampleGoogle.Call) throws {
            let failure = change { state in
                state.google.calls.append(call)
                defer { state.google.nextFailure = nil }
                return state.google.nextFailure
            }
            if let failure { throw failure }
        }

        private static func missing(_ what: String) -> DazeError { .NotFound(message: what) }

        // MARK: Accounts

        func setGoogleClientId(clientId: String) throws { try note(.setClientID(clientId)) }
        func accounts() throws -> [AccountView] { read { $0.google.accounts } }
        func syncStatus() throws -> [SyncStatusView] { read { $0.google.statuses } }
        func syncProblems() throws -> [ProblemView] { read { $0.google.problems } }
        func googleEventColors() throws -> [String] { ["#7986CB", "#33B679", "#8E24AA"] }

        func beginGoogleSignIn(accountId: String?) throws -> SignInView {
            try note(.beginSignIn(accountId))
            let state = change { state in
                let id = state.makeID("sign-in")
                state.google.signIns[id] = accountId
                return id
            }
            return SignInView(
                url: "https://accounts.example.com/sign-in?state=\(state)",
                callbackScheme: "com.googleusercontent.apps.sample")
        }

        func completeGoogleSignIn(redirectUrl: String) async throws -> AccountView {
            try note(.completeSignIn(redirectUrl))
            let items = URLComponents(string: redirectUrl)?.queryItems
            let key = items?.first { $0.name == "state" }?.value ?? ""
            return try change(calendars: true, events: true) { state in
                guard let wanted = state.google.signIns.removeValue(forKey: key) else {
                    throw DazeError.InvalidInput(
                        message: "sign-in callback does not match an active request; try again",
                        field: .general)
                }
                if let index = state.google.accounts.firstIndex(where: { $0.id == wanted }) {
                    state.google.accounts[index].needsSignIn = false
                    state.google.accounts[index].canManageCalendars = true
                    state.google.accounts[index].canShare = true
                    return state.google.accounts[index]
                }
                let id = state.makeID("account")
                let account = AccountView.sample(id: id, name: "robin@example.com")
                state.google.accounts.append(account)
                state.addGoogleCalendar(
                    "\(id)-main", "Robin Lake", "#3F51B5", account: account, .owner, isPrimary: true)
                return account
            }
        }

        func signOut(accountId: String, everywhere: Bool) async throws {
            try note(.signOut(accountId, everywhere: everywhere))
            change(calendars: true, events: true, alerts: true, settings: true) { state in
                let gone = Set(
                    state.google.statuses.filter { $0.accountId == accountId }.map(\.calendarId))
                state.calendars.removeAll { gone.contains($0.id) }
                state.events.removeAll { gone.contains($0.calendarID) }
                state.google.accounts.removeAll { $0.id == accountId }
                state.google.statuses.removeAll { gone.contains($0.calendarId) }
                state.google.problems.removeAll { gone.contains($0.calendarId) }
            }
        }

        func refreshAccount(accountId: String) async throws {
            try note(.refreshAccount(accountId))
            change(calendars: true) { state in
                for index in state.google.accounts.indices
                where state.google.accounts[index].id == accountId {
                    state.google.accounts[index].lastError = nil
                }
            }
        }

        /// Whether it is a Google calendar.
        func refreshGoogleCalendar(_ id: String) -> Bool {
            guard read({ $0.google.statuses.contains { $0.calendarId == id } }) else { return false }
            change(calendars: true) { state in
                state.google.calls.append(.refreshCalendar(id))
                for index in state.google.statuses.indices
                where state.google.statuses[index].calendarId == id {
                    state.google.statuses[index].lastError = nil
                    state.google.statuses[index].lastSyncedMs = Date.now.ms
                }
            }
            return true
        }

        func createGoogleCalendar(accountId: String, name: String, color: String) async throws
            -> CalendarView
        {
            try note(.createCalendar(account: accountId, name: name, color: color))
            return try change(calendars: true, settings: true) { state in
                guard let account = state.google.accounts.first(where: { $0.id == accountId })
                else { throw Self.missing(accountId) }
                let id = state.makeID("google")
                state.addGoogleCalendar(id, name, color, account: account, .owner)
                return state.calendars[try state.calendarIndex(id)]
            }
        }

        // MARK: Sharing

        func sharingRules(calendarId: String) async throws -> [SharingRuleView] {
            if let failure = change({ $0.google.nextFailure.take() }) { throw failure }
            return read { $0.google.rules[calendarId] ?? [] }
        }

        func shareCalendar(
            calendarId: String, grantee: GranteeView, role: AccessRoleView, notify: Bool
        ) async throws -> SharingRuleView {
            try note(.share(calendarId, grantee, role, notify: notify))
            return change { state in
                var rules = state.google.rules[calendarId] ?? []
                let rule = SharingRuleView(
                    id: rules.first { $0.grantee == grantee }?.id ?? state.makeID("rule"),
                    grantee: grantee, role: role)
                rules.removeAll { $0.id == rule.id }
                state.google.rules[calendarId] = rules + [rule]
                return rule
            }
        }

        func changeSharingRule(
            calendarId: String, ruleId: String, role: AccessRoleView, notify: Bool
        ) async throws -> SharingRuleView {
            try note(.changeRule(calendarId, ruleId, role, notify: notify))
            return try change { state in
                guard
                    let index = state.google.rules[calendarId]?.firstIndex(where: {
                        $0.id == ruleId
                    })
                else { throw Self.missing(ruleId) }
                state.google.rules[calendarId]![index].role = role
                return state.google.rules[calendarId]![index]
            }
        }

        func removeSharingRule(calendarId: String, ruleId: String) async throws {
            try note(.removeRule(calendarId, ruleId))
            change { $0.google.rules[calendarId]?.removeAll { $0.id == ruleId } }
        }

        // MARK: Problems

        private func settle(_ id: Int64, _ call: SampleGoogle.Call) throws {
            try note(call)
            try change(calendars: true, events: true, alerts: true) { state in
                guard state.google.problems.contains(where: { $0.id == id }) else {
                    throw Self.missing("unsent edit \(id)")
                }
                state.google.problems.removeAll { $0.id == id }
            }
        }

        func resolveConflict(id: Int64, choices: [FieldChoice]) throws {
            try settle(id, .resolveConflict(id, choices))
        }
        func resolveDeletedEvent(id: Int64, restore: Bool) throws {
            try settle(id, .resolveDeleted(id, restore: restore))
        }
        func retryChange(id: Int64) throws { try settle(id, .retry(id)) }
        func discardChange(id: Int64) throws { try settle(id, .discard(id)) }

        // MARK: Events

        func eventMore(eventId: String, key: String) throws -> EventMoreView {
            try read { state in
                let event = try state.event(eventId)
                return EventMoreView(
                    details: event.typeDetails,
                    canReply: event.attendees.contains(where: \.isSelf)
                        && state.google.statuses.contains { $0.calendarId == event.calendarID },
                    replyComment: event.replyComment, isMeetingPending: event.isMeetingPending)
            }
        }

        func saveEventWithExtras(draft: EventDraft, extras: EventExtras, scope: EditScope) throws
            -> String
        {
            try note(.save(extras, scope))
            if extras.notifyGuests { change { $0.emailed.append(draft.eventId ?? "") } }
            let id = try saveEvent(draft: draft, scope: scope)
            try change(events: true) { state in
                guard let index = state.events.firstIndex(where: { $0.id == id }) else {
                    throw Self.missing(id)
                }
                if let guests = extras.guests { state.events[index].invite(guests) }
                if let files = extras.attachments { state.events[index].attachments = files }
                if let details = extras.details { state.events[index].typeDetails = details }
                switch extras.meeting {
                case true where state.events[index].conference == nil:
                    state.events[index].isMeetingPending = true
                case false:
                    state.events[index].conference = nil
                    state.events[index].isMeetingPending = false
                default: break
                }
            }
            return id
        }

        func replyToInvitation(
            eventId: String, key: String, scope: EditScope, reply: RsvpView, comment: String?
        ) throws -> String {
            try note(.reply(event: eventId, scope, reply, comment: comment))
            return try change(events: true) { state in
                guard let day = Day(key: key) else { throw Self.missing(key) }
                return try state.replace(eventId, on: day, scope: scope) { event in
                    event.rsvp = reply
                    event.replyComment = comment ?? event.replyComment
                    for index in event.attendees.indices where event.attendees[index].isSelf {
                        event.attendees[index].rsvp = reply
                    }
                }
            }
        }
    }

    nonisolated extension SampleEvent {
        /// Replaces the guest list like the real engine: the current user and organizer remain,
        /// and existing invitees keep their replies.
        fileprivate mutating func invite(_ guests: [GuestInput]) {
            let before = attendees
            attendees = before.filter { $0.isSelf || $0.isOrganizer }
            for guest in guests where !attendees.contains(where: { $0.email == guest.email }) {
                var one =
                    before.first { $0.email == guest.email }
                    ?? AttendeeView(
                        name: guest.name, email: guest.email, rsvp: .needsAction, isSelf: false,
                        isOrganizer: false, isOptional: false, isResource: false)
                one.isOptional = guest.isOptional
                attendees.append(one)
            }
        }
    }

    nonisolated extension AccountView {
        static func sample(id: String, name: String?) -> AccountView {
            AccountView(
                id: id, source: .google, name: name, needsSignIn: false, canManageCalendars: true,
                canShare: true, lastError: nil, unsentChanges: 0)
        }
    }

    nonisolated extension CalendarCapabilities {
        static func google(role: AccessRoleView, isPrimary: Bool = false) -> CalendarCapabilities {
            let writes = ![.freeBusy, .reader].contains(role)
            return CalendarCapabilities(
                editEvents: writes, editCalendar: true, deleteCalendar: !isPrimary, guests: writes,
                conference: writes, attachments: writes, visibility: writes, availability: writes,
                eventTypes: writes && isPrimary, eventColors: writes, sharing: role == .owner)
        }
    }

    // MARK: - Fictional accounts

    nonisolated extension SampleEngine.State {
        mutating func addGoogleCalendar(
            _ id: String, _ name: String, _ color: String, account: AccountView,
            _ role: AccessRoleView, isPrimary: Bool = false, isHidden: Bool = false,
            syncedMinutesAgo: Int64 = 3, error: String? = nil
        ) {
            calendars.append(
                CalendarView(
                    id: id, source: .google, name: name, color: color, visible: !isHidden,
                    accountName: account.name,
                    capabilities: .google(role: role, isPrimary: isPrimary), defaultAlerts: nil,
                    muted: false, link: nil))
            google.statuses.append(
                SyncStatusView(
                    calendarId: id, accountId: account.id, role: role, isPrimary: isPrimary,
                    isHidden: isHidden, lastSyncedMs: Date.now.ms - syncedMinutesAgo * 60_000,
                    lastError: error, unsentChanges: 0))
        }

        mutating func fillGoogle(today: Day) {
            var studio = AccountView.sample(id: "studio", name: "alex@studio.example.com")
            studio.unsentChanges = 2
            var home = AccountView.sample(id: "home-google", name: "alex.rivera@example.com")
            home.needsSignIn = true
            home.canShare = false
            home.canManageCalendars = false
            google.accounts = [studio, home]
            addGoogleCalendar("g-alex", "Alex Rivera", "#1A73E8", account: studio, .owner, isPrimary: true)
            addGoogleCalendar("g-launch", "Launch Plan", "#8E24AA", account: studio, .owner)
            addGoogleCalendar(
                "g-team", "Design Team", "#00897B", account: studio, .writer)
            addGoogleCalendar(
                "g-rooms", "Room Bookings", "#616161", account: studio, .freeBusy,
                syncedMinutesAgo: 190, error: "Google timed out.")
            addGoogleCalendar(
                "g-archive", "Old Projects", "#795548", account: studio, .owner, isHidden: true)
            addGoogleCalendar(
                "g-home", "Alex at Home", "#D81B60", account: home, .owner, isPrimary: true,
                syncedMinutesAgo: 3_000)
            google.rules["g-launch"] = [
                SharingRuleView(
                    id: "user:alex@studio.example.com",
                    grantee: .user(email: "alex@studio.example.com"), role: .owner),
                SharingRuleView(
                    id: "user:priya@example.com", grantee: .user(email: "priya@example.com"),
                    role: .writer),
                SharingRuleView(
                    id: "group:design@studio.example.com",
                    grantee: .group(email: "design@studio.example.com"), role: .reader),
                SharingRuleView(
                    id: "domain:studio.example.com", grantee: .domain(name: "studio.example.com"),
                    role: .freeBusy),
            ]
            google.problems = Self.problems(today: today, zone: context.zone)
            addGoogleEvents(today: today)
        }

        private static func problems(today: Day, zone: String) -> [ProblemView] {
            func text(_ text: String) -> ConflictValueView {
                ConflictValueView(text: text, time: nil, repeat: nil)
            }
            func time(_ day: Day, _ hour: Int32, repeats: RepeatView = .none) -> ConflictValueView {
                func at(_ hour: Int32) -> LocalDateTime {
                    let date = day.localDate
                    return LocalDateTime(
                        year: date.year, month: date.month, day: date.day, hour: hour, minute: 30)
                }
                return ConflictValueView(
                    text: "",
                    time: .timed(start: at(hour), startZone: zone, end: at(hour + 1), endZone: zone),
                    repeat: repeats)
            }
            let weekly = RepeatView.rule(
                rule: RepeatRuleView(
                    frequency: .weekly, interval: 1, weekdays: [], monthly: .dayOfMonth, end: .never))
            return [
                ProblemView(
                    id: 1, calendarId: "g-team", eventId: "g-critique", title: "Design critique",
                    kind: .conflict(fields: [
                        ConflictFieldView(
                            field: .time, mine: time(today + 1, 10, repeats: weekly),
                            theirs: time(today + 1, 14)),
                        ConflictFieldView(
                            field: .location, mine: text("Studio 2"), theirs: text("")),
                        ConflictFieldView(
                            field: .guests, mine: text("jordan@example.com, priya@example.com"),
                            theirs: text("morgan@example.com (optional), priya@example.com")),
                    ])),
                ProblemView(
                    id: 2, calendarId: "g-launch", eventId: "g-press", title: "Press preview",
                    kind: .deleted(fields: [
                        ConflictFieldView(
                            field: .title, mine: text("Press preview and lunch"), theirs: text(""))
                    ])),
                ProblemView(
                    id: 3, calendarId: "g-alex", eventId: "g-allhands", title: "All hands",
                    kind: .refused(reason: "Google didn’t allow this change.")),
            ]
        }

        private mutating func addGoogleEvents(today: Day) {
            func person(
                _ name: String?, _ email: String, _ rsvp: RsvpView, isSelf: Bool = false,
                isOrganizer: Bool = false, isOptional: Bool = false, isResource: Bool = false
            ) -> AttendeeView {
                AttendeeView(
                    name: name, email: email, rsvp: rsvp, isSelf: isSelf, isOrganizer: isOrganizer,
                    isOptional: isOptional, isResource: isResource)
            }
            func event(
                _ id: String, _ calendar: String, _ title: String, _ day: Day, _ hour: Int,
                _ configure: (inout SampleEvent) -> Void
            ) {
                var event = SampleEvent(calendar, title)
                event.id = id
                event.start = day
                event.startMinute = hour * 60
                configure(&event)
                events.append(event)
            }
            let me = "alex@studio.example.com"
            event("g-critique", "g-team", "Design critique", today, 16) {
                $0.repeats = .rule(
                    rule: RepeatRuleView(
                        frequency: .weekly, interval: 1, weekdays: [], monthly: .dayOfMonth,
                        end: .never))
                $0.location = "Studio 2"
                $0.rsvp = .needsAction
                $0.attendees = [
                    person("Priya Raman", "priya@example.com", .accepted, isOrganizer: true),
                    person("Alex Rivera", me, .needsAction, isSelf: true),
                    person("Jordan Lee", "jordan@example.com", .tentative),
                    person("Morgan Diaz", "morgan@example.com", .declined, isOptional: true),
                    person("Studio 2", "studio-2@resource.example.com", .accepted, isResource: true),
                ]
                $0.conference = ConferenceView(
                    url: "https://meet.example.com/abc-defg-hij", label: "Google Meet", service: nil,
                    appUrl: nil)
                $0.attachments = [
                    AttachmentView(url: "https://files.example.com/critique", title: "Critique notes")
                ]
            }
            event("g-allhands", "g-alex", "All hands", today + 1, 11) {
                $0.attendees = [
                    person("Alex Rivera", me, .accepted, isSelf: true, isOrganizer: true),
                    person("Priya Raman", "priya@example.com", .needsAction),
                ]
                $0.rsvp = .accepted
                $0.isMeetingPending = true
                $0.visibility = .private
            }
            event("g-focus", "g-alex", "Focus time", today + 2, 9) {
                $0.type = .focusTime
                $0.typeDetails = .focusTime(
                    decline: .newConflicts, declineMessage: "Focused work until noon.",
                    doNotDisturb: true)
            }
            event("g-press", "g-launch", "Press preview and lunch", today + 3, 12) { _ in }
        }
    }
#endif
