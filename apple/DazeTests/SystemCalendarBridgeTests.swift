import DazeFFI
import EventKit
import Foundation
import Testing

@testable import Daze

nonisolated struct SystemCalendarBridgeTests {
    let home = FakeCalendar("home", "Home")
    let work = FakeCalendar("work", "Work")
    let google = FakeCalendar("google", "Google Work")
    let store: FakeEventStore
    let bridge: SystemCalendarBridge

    init() {
        store = FakeEventStore(accounts: [
            FakeAccount(.local, "On my Mac", [FakeCalendar("local", "Local")]),
            FakeAccount(.calDAV, "someone@gmail.com", [google]),
            FakeAccount(.calDAV, "iCloud", [home, work]),
            FakeAccount(.subscribed, "Subscriptions", [FakeCalendar("feed", "Feed")]),
        ])
        bridge = SystemCalendarBridge(store: store)
    }

    // MARK: Which calendars

    @Test func showsOnlyTheICloudAccountAmongSeveral() throws {
        store.eventList = [
            .hour("a", "Mine", in: home, at: 9), .hour("b", "From Google", in: google, at: 9),
        ]
        #expect(try bridge.calendars()?.map(\.id) == ["home", "work"])
        #expect(try bridge.calendars()?.map(\.account) == ["iCloud", "iCloud"])
        let day = store.eventList[0].start.ms
        // Even if the engine should ask for another account's.
        let shown = try bridge.occurrences(
            calendarIds: ["home", "google"], startMs: day, endMs: day + 1)
        #expect(shown.map(\.title) == ["Mine"])
        #expect(
            try bridge.occurrences(calendarIds: ["google"], startMs: day, endMs: day + 1).isEmpty)
    }

    @Test(arguments: [
        (EKSourceType.calDAV, "iCloud", false, true), (.mobileMe, "iCloud", false, true),
        // A family member's account, seen through this one.
        (.calDAV, "iCloud", true, false),
        (.calDAV, "Google", false, false), (.exchange, "iCloud", false, false),
        (.local, "iCloud", false, false),
    ])
    func recognizesICloud(kind: EKSourceType, name: String, isDelegated: Bool, isICloud: Bool) {
        let account = FakeAccount(kind, name, isDelegated: isDelegated)
        #expect(SystemCalendarBridge.isICloud(account) == isICloud)
    }

    @Test func tellsNoAccountFromAnAccountWithoutCalendars() throws {
        store.accountList = [FakeAccount(.calDAV, "Google", [google])]
        #expect(try bridge.calendars() == nil)
        store.accountList.append(FakeAccount(.calDAV, "iCloud"))
        #expect(try bridge.calendars() == [])
    }

    @Test func readsBirthdaysWithAndWithoutAnICloudAccountAndChangesNothingThere() throws {
        let birthdays = FakeCalendar("birthdays", "Birthdays")
        birthdays.hasBirthdays = true
        let account = FakeAccount(.birthdays, "Other", [birthdays])
        store.accountList.append(account)
        store.eventList = [
            .hour("a", "Mine", in: home, at: 9), .hour("b", "Kate’s Birthday", in: birthdays, at: 9),
        ]
        #expect(try bridge.calendars()?.map(\.isBirthdays) == [false, false, true])
        let day = store.eventList[0].start.ms
        let shown = try bridge.occurrences(
            calendarIds: ["home", "birthdays"], startMs: day, endMs: day + 1)
        #expect(shown.map(\.isBirthday) == [false, true])
        #expect(throws: SystemCalendarError.NotFound) {
            try bridge.updateCalendar(id: "birthdays", title: "Other", color: nil)
        }

        store.accountList = [account]
        #expect(try bridge.calendars()?.map(\.id) == ["birthdays"])
        #expect(try !bridge.hasICloudAccount())
        #expect(throws: SystemCalendarError.NotFound) {
            try bridge.createCalendar(title: "New", color: "#336699")
        }
    }

    @Test(arguments: [SystemAccess.notDetermined, .restricted, .denied, .writeOnly])
    func readsAndWritesNothingWithoutFullAccess(access: SystemAccess) {
        store.access = access
        #expect(throws: SystemCalendarError.NoAccess) { try bridge.calendars() }
        #expect(throws: SystemCalendarError.NoAccess) {
            try bridge.save(edits: [
                SystemEdit(target: nil, span: .thisEvent, changes: [.title(text: "New")])
            ])
        }
        #expect(store.calls.isEmpty && store.requests == 0)
    }

    // MARK: Reading an event

    @Test func readsEveryField() throws {
        let event = FakeEvent.hour("local", "Dinner", in: home, at: 18)
        event.externalID = "external"
        event.scheduledStart = event.start.addingTimeInterval(-7200)
        event.wasChangedAlone = true
        event.status = .tentative
        event.createdAt = Date(ms: 1000)
        event.modifiedAt = Date(ms: 2000)
        event.place = "Harbor Café"
        event.text = "Bring wine"
        event.link = URL(string: "https://example.com/dinner")
        event.zone = TimeZone(identifier: "Europe/Berlin")
        event.availability = .free
        event.rules = [EKRecurrenceRule(recurrenceWith: .weekly, interval: 2, end: nil)]
        let ada = FakePerson(
            name: "Ada", url: URL(string: "mailto:ada@example.com")!, participantRole: .chair)
        event.host = ada
        event.guests = [
            ada,
            FakePerson(
                name: nil, url: URL(string: "mailto:me@example.com")!, participantStatus: .declined,
                participantRole: .optional, isCurrentUser: true),
            FakePerson(
                name: "Loft", url: URL(string: "mailto:loft@example.com")!,
                participantStatus: .pending, participantType: .room),
        ]
        store.eventList = [event]

        let read = try #require(try bridge.findByLocalId(localId: "local"))
        let start = event.start.ms
        #expect(
            read.reference
                == SystemEventRef(
                    calendarId: "home", localId: "local", occurrenceMs: start - 7_200_000,
                    startMs: start, endMs: start + 3_600_000))
        #expect(read.externalId == "external")
        #expect(read.isDetached && read.isTentative && !read.isCanceled && !read.allDay)
        #expect((read.title, read.location, read.notes) == ("Dinner", "Harbor Café", "Bring wine"))
        #expect(read.url == "https://example.com/dinner")
        #expect(read.timeZone == "Europe/Berlin")
        #expect(read.availability == .free)
        #expect((read.createdMs, read.modifiedMs) == (1000, 2000))
        #expect(read.rules.map(\.interval) == [2])
        #expect(read.organizer == SystemPerson(name: "Ada", url: "mailto:ada@example.com"))
        #expect(read.attendees.map(\.reply) == [.accepted, .declined, .pending])
        #expect(read.attendees.map(\.isCurrentUser) == [false, true, false])
        #expect(read.attendees.map(\.isOptional) == [false, true, false])
        #expect(read.attendees.map(\.isResource) == [false, false, true])
    }

    @Test func aFloatingEventHasNoZone() throws {
        let event = FakeEvent.hour("local", "Pills", in: home, at: 8)
        event.zone = nil
        store.eventList = [event]
        #expect(try bridge.findByLocalId(localId: "local")?.timeZone == nil)
    }

    /// The rule objects are EventKit's own. They hold values and belong to no store.
    @Test(arguments: [
        SystemRule.test(.daily, interval: 3, end: .count(count: 5)),
        .test(.weekly, days: [(2, 0), (6, 0)], end: .until(ms: 1_800_000_000_000)),
        .test(.monthly, days: [(3, -1)]),
        .test(.monthly, monthDays: [1, -1]),
        .test(.monthly, days: [(2, 0), (3, 0), (4, 0), (5, 0), (6, 0)], positions: [-1]),
        .test(.yearly, months: [3, 9]),
        .test(.yearly, weeks: [20]),
        .test(.yearly, yearDays: [100, -1]),
    ])
    func aRepeatRuleIsTheSameAfterEventKitHadIt(rule: SystemRule) {
        var read = SystemRule(EKRecurrenceRule(rule))
        // EventKit chooses this itself and lets nobody set it.
        read.firstDayOfWeek = rule.firstDayOfWeek
        #expect(read == rule)
    }

    // MARK: Changing an event

    private func edit(_ event: FakeEvent, _ changes: SystemChange...) throws {
        let target = try #require(SystemEvent(event)).reference
        _ = try bridge.save(edits: [SystemEdit(target: target, span: .thisEvent, changes: changes)])
    }

    @Test func writesEveryField() throws {
        let event = FakeEvent.hour("a", "Old", in: home, at: 9)
        store.eventList = [event]
        let start = event.start.ms + 86_400_000
        try edit(
            event, .title(text: "New"), .location(text: "Pier 4"), .notes(text: "Notes"),
            .url(text: "https://example.com"), .availability(isFree: true), .calendar(id: "work"),
            .time(
                startMs: start, endMs: start + 60_000, allDay: false, timeZone: "Asia/Tokyo"),
            .rule(rule: .test(.daily, interval: 2)))
        #expect((event.name, event.place, event.text) == ("New", "Pier 4", "Notes"))
        #expect(event.link == URL(string: "https://example.com"))
        #expect(event.availability == .free)
        #expect(event.home?.id == "work")
        #expect((event.start.ms, event.end.ms) == (start, start + 60_000))
        #expect(event.zone?.identifier == "Asia/Tokyo")
        #expect(event.rules.first?.interval == 2)
    }

    @Test func clearsWhatWasTakenOut() throws {
        let event = FakeEvent.hour("a", "Old", in: home, at: 9)
        event.place = "Pier 4"
        event.text = "Notes"
        event.link = URL(string: "https://example.com")
        event.rules = [EKRecurrenceRule(recurrenceWith: .daily, interval: 1, end: nil)]
        store.eventList = [event]
        let day = event.start.ms
        try edit(
            event, .location(text: nil), .notes(text: nil), .url(text: nil), .rule(rule: nil),
            .time(startMs: day, endMs: day + 86_399_000, allDay: true, timeZone: nil))
        #expect(event.place == nil && event.text == nil && event.link == nil)
        #expect(event.rules.isEmpty)
        #expect(event.isAllDay && event.zone == nil)
    }

    @Test func leavesFieldsAloneThatWereNotChanged() throws {
        let event = FakeEvent.hour("a", "Old", in: home, at: 9)
        event.place = "Pier 4"
        event.availability = .tentative
        store.eventList = [event]
        try edit(event, .title(text: "New"))
        #expect((event.place, event.availability) == ("Pier 4", .tentative))
    }

    @Test func savesSeveralEditsInOrderAndCommitsOnce() throws {
        let changed = FakeEvent.hour("changed", "Changed", in: home, at: 9)
        let rest = FakeEvent.hour("rest", "Rest", in: home, day: 20, at: 9)
        store.eventList = [rest, changed]
        let edits = try [(changed, SystemSpan.thisEvent), (rest, .futureEvents)].map {
            SystemEdit(
                target: try #require(SystemEvent($0)).reference, span: $1,
                changes: [.notes(text: "Agenda")])
        }
        let saved = try bridge.save(edits: edits)
        #expect(
            store.calls == [.save("changed", .thisEvent), .save("rest", .futureEvents), .commit])
        #expect(saved.map(\.title) == ["Changed", "Rest"])
        #expect(saved.map(\.notes) == ["Agenda", "Agenda"])
    }

    @Test func keepsNothingWhenOneOfSeveralEditsFails() throws {
        let events = [
            FakeEvent.hour("a", "A", in: home, at: 9), .hour("b", "B", in: home, at: 11),
        ]
        store.eventList = events
        store.failure = ("B", EKError(.startDateCollidesWithOtherOccurrence))
        let edits = try events.map {
            SystemEdit(
                target: try #require(SystemEvent($0)).reference, span: .thisEvent,
                changes: [.notes(text: "x")])
        }
        let error = #expect(throws: SystemCalendarError.self) { try bridge.save(edits: edits) }
        guard case .Refused = error else {
            Issue.record("\(String(describing: error))")
            return
        }
        #expect(store.calls == [.save("a", .thisEvent), .discard])
    }

    @Test func changesNothingWhenATargetIsGoneOrIsAnotherOccurrence() throws {
        let event = FakeEvent.hour("a", "A", in: home, at: 9)
        store.eventList = [event]
        let right = try #require(SystemEvent(event)).reference
        var (gone, otherDay, elsewhere) = (right, right, right)
        gone.localId = "b"
        otherDay.occurrenceMs -= 86_400_000
        elsewhere.calendarId = "work"
        for wrong in [gone, otherDay, elsewhere] {
            #expect(throws: SystemCalendarError.NotFound) {
                try bridge.remove(removals: [
                    SystemRemoval(target: right, span: .thisEvent),
                    SystemRemoval(target: wrong, span: .futureEvents),
                ])
            }
        }
        #expect(store.calls.isEmpty)
        try bridge.remove(removals: [SystemRemoval(target: right, span: .futureEvents)])
        #expect(store.calls == [.remove("a", .futureEvents), .commit])
    }

    @Test func explainsARefusalWithoutEventKitsWording() {
        let secret = [NSLocalizedDescriptionKey: "Dentist can’t be moved"]
        func mapped(_ code: EKError.Code) -> SystemCalendarError {
            SystemCalendarError(NSError(domain: EKErrorDomain, code: code.rawValue, userInfo: secret))
        }
        #expect(mapped(.eventStoreNotAuthorized) == .NoAccess)
        guard case .ReadOnly(let message) = mapped(.invitesCannotBeMoved) else {
            Issue.record("an invitation is read-only")
            return
        }
        #expect(!message.contains("Dentist"))
    }

    @Test func createsRecolorsAndRemovesACalendarInICloud() throws {
        let created = try bridge.createCalendar(title: "Trips", color: "#112233")
        #expect((created.title, created.color) == ("Trips", "#112233"))
        #expect(store.accountList[2].calendars.map(\.name) == ["Home", "Work", "Trips"])
        try bridge.updateCalendar(id: "home", title: nil, color: "#445566")
        #expect((home.name, home.hex) == ("Home", "#445566"))
        try bridge.removeCalendar(id: "home")
        #expect(store.accountList[2].calendars.map(\.name) == ["Work", "Trips"])
        #expect(throws: SystemCalendarError.NotFound) { try bridge.removeCalendar(id: "google") }
    }

    @Test func readsAColorFromAnotherColorSpace() {
        #expect(CalendarColor.hex(of: CGColor(gray: 1, alpha: 1)) == "#FFFFFF")
    }
}

nonisolated extension SystemRule {
    static func test(
        _ frequency: SystemFrequency, interval: UInt32 = 1, days: [(UInt8, Int32)] = [],
        monthDays: [Int32] = [], months: [Int32] = [], weeks: [Int32] = [], yearDays: [Int32] = [],
        positions: [Int32] = [], end: SystemRuleEnd = .never
    ) -> SystemRule {
        SystemRule(
            frequency: frequency, interval: interval,
            daysOfWeek: days.map { SystemWeekday(weekday: $0.0, weekNumber: $0.1) },
            daysOfMonth: monthDays, monthsOfYear: months, weeksOfYear: weeks, daysOfYear: yearDays,
            setPositions: positions, firstDayOfWeek: 0, end: end)
    }
}
