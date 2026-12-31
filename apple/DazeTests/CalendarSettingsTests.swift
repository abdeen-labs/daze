import DazeFFI
import Foundation
import Synchronization
import Testing

@testable import Daze

@MainActor
struct OptimisticValueTests {
    @Test func showsAChangeWhileItIsBeingSaved() async {
        let value = OptimisticValue(1)
        await value.change(to: 2) {
            #expect(value.value == 2)
            // A report from before the change doesn't undo it.
            value.receive(1)
            #expect(value.value == 2)
            return true
        }
        #expect(value.value == 2)
        value.receive(3)
        #expect(value.value == 3)
    }

    @Test func goesBackWhenSavingFails() async {
        let value = OptimisticValue("old")
        #expect(await value.change(to: "new") { false } == false)
        #expect(value.value == "old")
    }
}

struct LinkAddressTests {
    @Test(arguments: [
        "https://example.com/a.ics", "webcal://example.com/a.ics", " WebCal://example.com/a.ics\n",
        "webcals://example.com/a.ics", "http://example.com/a.ics",
        "https://example.com:8443/a.ics?token=x%20y#top",
    ])
    func accepts(address: String) {
        #expect(LinkAddress.problem(with: address) == nil)
    }

    @Test(arguments: [
        ("", LinkAddress.Problem.empty), ("  \n", .empty),
        ("example.com/a.ics", .unsupportedScheme), ("ftp://example.com/a.ics", .unsupportedScheme),
        ("file:///etc/hosts", .unsupportedScheme), ("https://", .noSite),
        ("webcal:///a.ics", .noSite), ("https://user:pass@example.com/a.ics", .containsPassword),
        ("https://user@example.com/a.ics", .containsPassword),
    ])
    func rejects(address: String, problem: LinkAddress.Problem) {
        #expect(LinkAddress.problem(with: address) == problem)
    }
}

struct CalendarColorTests {
    @Test func suggestsAColorNoCalendarHas() {
        #expect(CalendarColor.unused(among: []).hex == "#1A73E8")
        #expect(CalendarColor.unused(among: ["#1a73e8", "#33B679"]).hex == "#F4511E")
        #expect(CalendarColor.unused(among: CalendarColor.palette.map(\.hex)).hex == "#1A73E8")
    }

    @Test func writesHexWithinRange() {
        #expect(CalendarColor.hex(red: 1, green: 0.0196, blue: 0) == "#FF0500")
        #expect(CalendarColor.hex(red: 1.3, green: -0.2, blue: 0.5) == "#FF0080")
    }
}

@MainActor
struct AddCalendarTests {
    @Test func createsALocalCalendar() async throws {
        let temporary = try TemporaryEngine()
        let model = AddCalendarModel(engine: temporary.client)
        #expect(!model.canSubmit)
        model.name = "  Travel "
        model.color = "#D50000"
        let id = try #require(await model.submit())
        let calendar = try #require(try temporary.engine.calendars().first { $0.id == id })
        #expect(calendar.name == "Travel")
        #expect(calendar.color == "#D50000")
    }

    @Test func subscribesAndForgetsTheAddress() async throws {
        let engine = SampleEngine(empty: true)
        let model = AddCalendarModel(engine: EngineClient { engine })
        model.kind = .link
        model.address = "webcal://example.com/private-token.ics"
        let id = try #require(await model.submit())
        #expect(model.address.isEmpty)
        #expect(try engine.calendars().map(\.id) == [id])
        #expect(try engine.calendars()[0].link?.displayUrl == "https://example.com")
    }

    @Test func aBadAddressIsExplainedWithoutACall() async {
        let model = AddCalendarModel(engine: EngineClient { throw DazeError.Internal(message: "called") })
        model.kind = .link
        model.address = "example.com/a.ics"
        #expect(await model.submit() == nil)
        #expect(model.failure == "URL must start with https:// or webcal://.")
        model.address += "s"
        #expect(model.failure == nil)
    }

    /// Nothing listens on port 9 of this Mac, so no other machine is contacted.
    @Test func theEnginesReasonIsShown() async throws {
        let temporary = try TemporaryEngine()
        let model = AddCalendarModel(engine: temporary.client)
        model.kind = .link
        model.address = "https://127.0.0.1:9/private-token.ics"
        #expect(await model.submit() == nil)
        #expect(model.failure == "Couldn't reach the calendar server.")
        #expect(!model.isWorking)
        #expect(try temporary.engine.calendars().allSatisfy { $0.source != .link })
    }

    @Test func otherFailuresKeepTheAppsWording() {
        #expect(
            LinkFailure.message(for: DazeError.Network(message: "odd"), during: .subscribe)
                == "Couldn’t reach the calendar server. Check your internet connection and try again.")
        #expect(
            LinkFailure.message(for: DazeError.InvalidInput(message: "x", field: .general), during: .subscribe)
                == "Enter a valid calendar URL and try again.")
    }

    @Test func cancelingTakesALateCalendarAwayAgain() async throws {
        let engine = SampleEngine(empty: true)
        let model = AddCalendarModel(engine: EngineClient { engine })
        model.kind = .link
        model.address = "https://example.com/a.ics"
        let submission = Task { await model.submit() }
        while !model.isWorking { await Task.yield() }
        model.cancel()
        #expect(!model.isWorking)
        #expect(model.address.isEmpty)
        #expect(await submission.value == nil)
        #expect(try engine.calendars().isEmpty)
        #expect(model.failure == nil)
    }
}

@MainActor
struct CalendarSettingsTests {
    @Test func changesReachTheEngine() async throws {
        let temporary = try TemporaryEngine()
        let calendar = try temporary.engine.createLocalCalendar(name: "Work", color: "#1A73E8")
        let model = CalendarDetailModel(
            calendar: calendar, commands: SettingsCommands(engine: temporary.client))
        func stored() throws -> CalendarView? {
            try temporary.engine.calendars().first { $0.id == calendar.id }
        }
        model.nameDraft = " Office "
        await model.commitName()
        await model.setColor("#33B679")
        await model.setVisible(false)
        await model.setMuted(true)
        #expect(try stored() == model.calendar.value)
        #expect(try stored()?.muted == true)
        #expect(try stored()?.name == "Office")
        model.nameDraft = "   "
        await model.commitName()
        #expect(model.nameDraft == "Office")
        await model.setUsesOwnAlerts(true, appDefaults: AlertDefaultsView(timed: [], allDay: []))
        #expect(try stored()?.defaultAlerts == AlertDefaultsView(timed: [], allDay: []))
        await model.setUsesOwnAlerts(false, appDefaults: AlertDefaultsView(timed: [], allDay: []))
        #expect(try stored()?.defaultAlerts == nil)
    }

    @Test func aNameBeingTypedSurvivesAReload() {
        var calendar = CalendarView.sample(id: "a", source: .local, name: "Work", color: "#1A73E8")
        let model = CalendarDetailModel(
            calendar: calendar,
            commands: SettingsCommands(engine: EngineClient { SampleEngine(empty: true) }))
        model.nameDraft = "Wor"
        calendar.color = "#33B679"
        model.receive(calendar)
        #expect(model.nameDraft == "Wor")
        #expect(model.calendar.value.color == "#33B679")
        model.nameDraft = "Work"
        calendar.name = "Office"
        model.receive(calendar)
        #expect(model.nameDraft == "Office")
    }

    /// What a calendar doesn't allow never reaches the engine.
    @Test func capabilitiesAreHonored() async {
        var calendar = CalendarView.sample(id: "a", source: .google, name: "Team", color: "#1A73E8")
        calendar.capabilities.editCalendar = false
        calendar.capabilities.deleteCalendar = false
        let calls = Mutex(0)
        let commands = SettingsCommands(
            engine: EngineClient {
                calls.withLock { $0 += 1 }
                throw DazeError.Internal(message: "called")
            })
        let model = CalendarDetailModel(calendar: calendar, commands: commands)
        model.nameDraft = "Mine"
        await model.commitName()
        await model.setColor("#33B679")
        await model.refresh()
        await CalendarListModel(calendars: [calendar], commands: commands).delete(calendar)
        #expect(calls.withLock { $0 } == 0)
        #expect(model.nameDraft == "Team")
        #expect(model.calendar.value == calendar)
        // Hiding it is always possible.
        await model.setVisible(false)
        #expect(calls.withLock { $0 } == 1)
        #expect(commands.notice != nil)
        #expect(model.calendar.value.visible)
    }

    @Test func onlyCalendarsThatTakeEventsCanBeTheDefault() {
        let calendars: [CalendarView] = [
            .sample(id: "a", source: .local, name: "A", color: "#1A73E8"),
            .sample(id: "b", source: .link, name: "B", color: "#1A73E8"),
        ]
        #expect(GeneralSettingsModel.choices(from: calendars).map(\.id) == ["a"])
        #expect(GeneralSettingsModel.lengths(including: 25).prefix(4) == [15, 20, 25, 30])
        #expect(GeneralSettingsModel.lengths(including: 60) == GeneralSettingsModel.eventLengths)
    }

    @Test func generalSettingsReachTheEngine() async throws {
        let temporary = try TemporaryEngine()
        _ = try temporary.engine.createLocalCalendar(name: "A", color: "#1A73E8")
        let second = try temporary.engine.createLocalCalendar(name: "B", color: "#33B679")
        let model = GeneralSettingsModel(commands: SettingsCommands(engine: temporary.client))
        await model.load()
        await model.setDefaultCalendar(second.id)
        for minutes in GeneralSettingsModel.eventLengths { await model.setEventMinutes(minutes) }
        #expect(
            try temporary.engine.appSettings()
                == AppSettings(
                    defaultCalendarId: second.id, defaultCalendarIsChosen: true,
                    defaultEventMinutes: 240))
        #expect(model.settings.value == (try temporary.engine.appSettings()))
    }

    @Test func aGroupIsReorderedInTheEngine() async throws {
        let temporary = try TemporaryEngine()
        for name in ["A", "B", "C"] {
            _ = try temporary.engine.createLocalCalendar(name: name, color: "#1A73E8")
        }
        let calendars = try temporary.engine.calendars()
        let list = CalendarListModel(
            calendars: calendars, commands: SettingsCommands(engine: temporary.client))
        let ids = calendars.map(\.id)
        await list.reorder(ids.reversed())
        #expect(try temporary.engine.calendars().map(\.id) == ids.reversed())
        // The list shows it before the calendars are reloaded.
        #expect(list.groups(of: calendars).flatMap(\.calendars).map(\.id) == ids.reversed())
    }

    @Test func aReportedRefreshProblemIsShown() async throws {
        let engine = SampleEngine()
        let calendar = try #require(try engine.calendars().first { $0.id == "league" })
        let model = CalendarDetailModel(
            calendar: calendar, commands: SettingsCommands(engine: EngineClient { engine }))
        #expect(model.linkProblem == "The calendar server timed out.")
        await model.refresh()
        model.receive(try #require(try engine.calendars().first { $0.id == "league" }))
        #expect(model.linkProblem == nil)
        #expect(!model.isRefreshing)
    }
}
