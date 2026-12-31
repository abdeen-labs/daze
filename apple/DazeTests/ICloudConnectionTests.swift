import DazeFFI
import EventKit
import Foundation
import Testing

@testable import Daze

/// iCloud integration tests against the real engine using `FakeEventStore`.
@MainActor
struct ICloudConnectionTests {
    let home = FakeCalendar("home", "Home")
    let store: FakeEventStore
    let engine: TemporaryEngine
    let model: AppModel

    init() throws {
        store = FakeEventStore(
            access: .notDetermined, accounts: [FakeAccount(.calDAV, "iCloud", [home])])
        let bridge = SystemCalendarBridge(store: store)
        engine = try TemporaryEngine()
        try engine.engine.setSystemCalendars(store: bridge)
        let context = DateContext.test()
        let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 8)
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.icloud")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.icloud")
        model = AppModel(
            engine: engine.client, clock: SystemClock(now: now, context: context),
            defaults: defaults, iCloud: ICloudConnection(bridge: bridge))
    }

    private var iCloudCalendars: [CalendarView] { model.calendars.filter { $0.source == .iCloud } }

    @Test func asksOnlyWhenThePersonConnectsAndThenShowsTheirCalendars() async {
        store.eventList = [.hour("a", "Dentist", in: home, at: 9)]
        await model.start()
        await model.iCloud.recheck()
        #expect(model.iCloud.state == .notAsked)
        #expect(!model.iCloud.isAccountListed)
        #expect(store.requests == 0)
        #expect(iCloudCalendars.isEmpty)

        await model.iCloud.connect()
        #expect(store.requests == 1)
        #expect(model.iCloud.state == .connected)
        #expect(await model.wait { $0.occurrences.map(\.title) == ["Dentist"] })
        #expect(CalendarGroup.groups(of: model.calendars).map(\.title).contains("iCloud"))
    }

    @Test(arguments: [
        (SystemAccess.denied, ICloudConnection.State.denied), (.writeOnly, .denied),
        (.restricted, .restricted),
    ])
    func saysWhyThereAreNoCalendars(access: SystemAccess, state: ICloudConnection.State) async {
        store.answer = access
        await model.start()
        await model.iCloud.connect()
        #expect(model.iCloud.state == state)
        // Keep iCloud listed on the Accounts page so the user sees the permission status.
        #expect(model.iCloud.isAccountListed)
        #expect(iCloudCalendars.isEmpty)
        // System permission prompts are only shown once; avoid redundant requests.
        await model.iCloud.connect()
        #expect(store.requests == 1)

        // Access granted in System Settings and app returns to foreground.
        store.access = .full
        await model.iCloud.recheck()
        #expect(model.iCloud.state == .connected)
        #expect(await model.wait { _ in !iCloudCalendars.isEmpty })
    }

    @Test func saysWhenThereIsNoICloudAccount() async {
        store.access = .full
        store.accountList = [FakeAccount(.calDAV, "Google", [FakeCalendar("g", "Work")])]
        await model.start()
        #expect(model.iCloud.state == .noAccount)
        #expect(iCloudCalendars.isEmpty)
    }

    @Test func showsBirthdaysWithoutAnICloudAccount() async {
        let birthdays = FakeCalendar("birthdays", "Birthdays")
        birthdays.hasBirthdays = true
        store.accountList = [FakeAccount(.birthdays, "Other", [birthdays])]
        store.eventList = [.hour("a", "Kate’s Birthday", in: birthdays, at: 9)]
        await model.start()
        await model.iCloud.connect()
        #expect(model.iCloud.state == .noAccount)
        #expect(await model.wait { $0.occurrences.map(\.title) == ["Kate’s Birthday"] })
        #expect(model.occurrences.first?.canEdit == false)
        #expect(iCloudCalendars.isEmpty)
    }

    @Test func aChangeInAnotherAppAppears() async {
        store.access = .full
        let event = FakeEvent.hour("a", "Dentist", in: home, at: 9)
        store.eventList = [event]
        await model.start()
        await model.iCloud.recheck()
        try? engine.engine.systemCalendarsChanged()
        #expect(await model.wait { $0.occurrences.map(\.title) == ["Dentist"] })
        event.name = "Orthodontist"
        store.post()
        #expect(await model.wait { $0.occurrences.map(\.title) == ["Orthodontist"] })
        store.access = .denied
        store.post()
        #expect(await model.wait { $0.occurrences.isEmpty && $0.iCloud.state == .denied })
    }

    @Test func anEditInTheAppReachesTheStore() async throws {
        store.access = .full
        let event = FakeEvent.hour("a", "Dentist", in: home, at: 9)
        store.eventList = [event]
        try engine.engine.systemCalendarsChanged()
        await model.start()
        let shown = try #require(model.occurrences.first)
        await model.perform(.saveEvent) { engine in
            var draft = try engine.draftForEditing(eventId: shown.eventId, key: shown.key)
            draft.title = "Orthodontist"
            draft.alerts = [.before(minutes: 45)]
            _ = try engine.saveEvent(draft: draft, scope: .allEvents)
        }
        #expect(model.notice == nil)
        #expect(event.name == "Orthodontist")
        #expect(await model.wait { $0.occurrences.map(\.title) == ["Orthodontist"] })
        let detail = try engine.engine.eventDetail(eventId: shown.eventId, key: shown.key)
        #expect(detail.effectiveAlerts == [.before(minutes: 45)])
    }

    @Test func addsACalendarToICloud() async throws {
        store.access = .full
        try engine.engine.systemCalendarsChanged()
        let adding = AddCalendarModel(engine: engine.client, offersICloud: true)
        adding.kind = .iCloud
        adding.name = "Trips"
        let id = try #require(await adding.submit())
        let calendar = try engine.engine.calendars().first { $0.id == id }
        #expect(calendar?.source == .iCloud)
        #expect(store.accountList[0].calendars.map(\.name) == ["Home", "Trips"])
    }
}
