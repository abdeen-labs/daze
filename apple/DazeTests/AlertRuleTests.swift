import DazeFFI
import Foundation
import Testing

@testable import Daze

struct RuleWordingTests {
    private let wording = RuleWording(
        locale: .us,
        calendars: [
            .sample(id: "work", source: .local, name: "Work", color: "#1A73E8"),
            .sample(id: "home", source: .local, name: "Home", color: "#33B679"),
        ])

    private func summary(_ rule: AlertRuleView) -> String {
        wording.summary(of: rule).plainSpaces
    }

    @Test func readsAsASentence() {
        #expect(summary(.test([.hasLocation(value: true)])) == "Events with a location: also alert 2 hours before")
    }

    @Test(arguments: [
        (ConditionView.allDay(value: true), "All-day events"),
        (.allDay(value: false), "Timed events"),
        (.hasGuests(value: true), "Events with guests"),
        (.hasGuests(value: false), "Events with no guests"),
        (.hasLocation(value: false), "Events with no location"),
        (.hasVideoLink(value: true), "Events with a video link"),
        (.hasVideoLink(value: false), "Events with no video link"),
        (.rsvp(statuses: [.accepted]), "Events with the reply “Going”"),
        (.rsvp(statuses: [.tentative, .needsAction]), "Events with the reply “Maybe” or “Not answered”"),
        (.rsvp(statuses: []), "Events with a reply you haven’t chosen"),
        (.eventType(types: [.focusTime, .outOfOffice, .birthday]), "Events with the type “Focus time”, “Out of office”, or “Birthday”"),
        (.eventType(types: []), "Events with a type you haven’t chosen"),
        (.titleContains(text: " standup "), "Events with “standup” in the title"),
        (.titleContains(text: " "), "Events with title text you haven’t entered"),
        (.duration(comparison: .atLeast, minutes: 90), "Events with a length of at least 1 hour, 30 minutes"),
        (.duration(comparison: .atMost, minutes: 15), "Events with a length of at most 15 minutes"),
        (.timeOfDay(fromMinute: 540, toMinute: 1020), "Events with a start between 9:00 AM and 5:00 PM"),
        (.timeOfDay(fromMinute: 1320, toMinute: 1440), "Events with a start between 10:00 PM and 12:00 AM"),
    ])
    func describesEveryKindOfCondition(condition: ConditionView, events: String) {
        #expect(summary(.test([condition])) == "\(events): also alert 2 hours before")
    }

    @Test func combinesConditions() {
        #expect(
            summary(.test([.hasGuests(value: true), .allDay(value: false), .hasLocation(value: true)]))
                == "Timed events with guests and a location: also alert 2 hours before")
        // Two that contradict each other are both still said.
        #expect(
            summary(.test([.allDay(value: true), .allDay(value: false)]))
                == "All-day events with a start time: also alert 2 hours before")
    }

    @Test func namesTheCalendars() {
        #expect(summary(.test(calendars: ["work"])) == "All events, in Work: also alert 2 hours before")
        #expect(summary(.test(calendars: ["work", "home"])) == "All events, in Work or Home: also alert 2 hours before")
        #expect(summary(.test(calendars: ["gone", "home"])) == "All events, in Home or a deleted calendar: also alert 2 hours before")
        #expect(summary(.test(calendars: ["gone", "lost"])) == "All events, in 2 deleted calendars: also alert 2 hours before")
        #expect(summary(.test(calendars: [])) == "All events, in no calendar: also alert 2 hours before")
    }

    @Test func saysWhatHappens() {
        #expect(summary(.test(action: .replace)) == "All events: only alert 2 hours before")
        #expect(summary(.test(action: .replace, alerts: [])) == "All events: no alerts")
        #expect(summary(.test(alerts: [])) == "All events: no extra alerts")
    }
}

struct ListOrderTests {
    private let ids = ["a", "b", "c", "d"]

    @Test(arguments: [
        (["a"], "c", "bacd"), (["d"], "a", "dabc"), (["b"], nil, "acdb"), (["b"], "c", "abcd"),
        (["b"], "b", "abcd"), (["d", "a"], "c", "bdac"), (["d"], "d", "abcd"), (["a"], "gone", "bcda"),
        (["gone"], "a", "abcd"),
    ] as [([String], String?, String)])
    func movesInFrontOfAnItem(moved: [String], next: String?, result: String) {
        #expect(ListOrder.moving(moved, before: next, in: ids).joined() == result)
    }

    @Test func movesByOnePlace() {
        #expect(ListOrder.moving("b", by: 1, in: ids)?.joined() == "acbd")
        #expect(ListOrder.moving("b", by: -1, in: ids)?.joined() == "bacd")
        #expect(ListOrder.moving("a", by: -1, in: ids) == nil)
        #expect(ListOrder.moving("d", by: 1, in: ids) == nil)
        #expect(ListOrder.moving("x", by: 1, in: ids) == nil)
    }

    @Test func aGroupsNewOrderLeavesOtherGroupsAlone() {
        // a and c are one group, b and d another.
        #expect(ListOrder.applying(["c", "a"], to: ids).joined() == "cbad")
    }
}

@MainActor
struct RuleEditorTests {
    private let engine = EngineClient { SampleEngine(empty: true) }

    @Test func aRuleSurvivesTheEditorUnchanged() {
        let rule = AlertRuleView.test(
            id: "r", name: "Everything", calendars: ["gone", "work"],
            [
                .allDay(value: false), .hasGuests(value: true), .hasLocation(value: false),
                .hasVideoLink(value: true), .rsvp(statuses: [.declined]),
                .eventType(types: [.fromGmail]), .titleContains(text: "a"),
                .titleContains(text: "b"), .duration(comparison: .atMost, minutes: 95),
                .timeOfDay(fromMinute: 1320, toMinute: 360),
            ], action: .replace, alerts: [.before(minutes: 0), .onDay(daysBefore: 2, minuteOfDay: 480)])
        let editor = RuleEditorModel(rule, engine: engine)
        #expect(editor.rule == rule)
        #expect(editor.problem == nil)
        #expect(!editor.isNew)
    }

    @Test func saysWhatIsMissing() {
        let editor = RuleEditorModel(nil, engine: engine)
        #expect(editor.problem == nil)
        editor.coversAllCalendars = false
        #expect(editor.problem == .noCalendars)
        editor.setCovers(true, calendarID: "work")
        editor.addCondition(.title)
        #expect(editor.problem == .noTitleText)
        let title = editor.conditions[0].id
        editor.setCondition(.titleContains(text: "  "), of: title)
        #expect(editor.problem == .noTitleText)
        editor.setCondition(.titleContains(text: " x "), of: title)
        #expect(editor.problem == nil)
        #expect(editor.rule.conditions == [.titleContains(text: "x")])
        editor.setCondition(.rsvp(statuses: []), of: title)
        #expect(editor.problem == .noReply)
        editor.setCondition(.eventType(types: []), of: title)
        #expect(editor.problem == .noEventType)
        editor.setCondition(.timeOfDay(fromMinute: 60, toMinute: 60), of: title)
        #expect(editor.problem == .emptyTimeSpan)
        editor.removeCondition(title)
        editor.alerts = []
        #expect(editor.problem == .noAlerts)
        editor.action = .replace
        #expect(editor.problem == nil)
    }

    @Test func offersEachKindAsOftenAsItMakesSense() {
        let editor = RuleEditorModel(nil, engine: engine)
        #expect(editor.kindsToAdd == ConditionKind.allCases)
        for kind in ConditionKind.allCases { editor.addCondition(kind) }
        #expect(editor.kindsToAdd == [.title, .length])
        editor.addCondition(.length)
        #expect(editor.kindsToAdd == [.title])
        #expect(editor.rule.conditions.last == .duration(comparison: .atMost, minutes: 120))
    }

    @Test func changingALengthsUnitKeepsTheNumber() {
        let editor = RuleEditorModel(nil, engine: engine)
        editor.addCondition(.length)
        let id = editor.conditions[0].id
        #expect(editor.conditions[0].unit == .hours)
        editor.setLengthUnit(.days, of: id)
        #expect(editor.rule.conditions == [.duration(comparison: .atLeast, minutes: 1440)])
    }

    @Test func missingCalendarsStayUntilRemoved() {
        let work = CalendarView.sample(id: "work", source: .local, name: "Work", color: "#1A73E8")
        let editor = RuleEditorModel(.test(id: "r", calendars: ["gone", "work"]), engine: engine)
        #expect(editor.missingCalendars(among: [work]) == ["gone"])
        #expect(editor.rule.calendarIds == ["gone", "work"])
        editor.coversAllCalendars = true
        #expect(editor.missingCalendars(among: [work]).isEmpty)
        editor.coversAllCalendars = false
        editor.forgetMissingCalendars(among: [work])
        #expect(editor.rule.calendarIds == ["work"])
    }

    @Test func aFailedSaveIsExplained() async throws {
        let temporary = try TemporaryEngine()
        let editor = RuleEditorModel(.test(id: "gone"), engine: temporary.client)
        #expect(await editor.save() == false)
        #expect(editor.failure?.message == "This rule or calendar no longer exists.")
        #expect(!editor.isSaving)
    }
}

/// The settings window's models over the real engine.
@MainActor
struct AlertSettingsEngineTests {
    /// The example in the spec: Meetings alerts at 10 and 5 minutes, Personal at 1 hour, any
    /// event with a location also at 2 hours, and all-day events at 9:00 the day before.
    @Test func theSpecsExample() async throws {
        let temporary = try TemporaryEngine()
        let engine = temporary.engine
        let commands = SettingsCommands(engine: temporary.client)
        let settings = AlertSettingsModel(commands: commands)
        await settings.load()

        var allDay = AlertRows([], kind: .allDay)
        allDay.add(.dayAndTime)
        await settings.setAllDayDefaults(allDay.specs)
        let appDefaults = try #require(settings.settings.value?.appDefaults)

        func add(_ name: String, edit: (inout AlertRows) -> Void) async throws -> String {
            let adding = AddCalendarModel(engine: temporary.client)
            adding.name = name
            let id = try #require(await adding.submit())
            let calendar = try #require(try engine.calendars().first { $0.id == id })
            let detail = CalendarDetailModel(calendar: calendar, commands: commands)
            await detail.setUsesOwnAlerts(true, appDefaults: appDefaults)
            var rows = AlertRows(detail.calendar.value.defaultAlerts?.timed ?? [], kind: .timed)
            rows.rows.forEach { rows.remove($0.id) }
            edit(&rows)
            await detail.setTimedAlerts(rows.specs)
            return id
        }
        let meetings = try await add("Meetings") { rows in
            rows.add(.relative)
            rows.add(.relative)
            rows.setAmount(5, of: rows.rows[1].id)
        }
        let personal = try await add("Personal") { rows in
            rows.add(.relative)
            rows.setForm(.before(.hours), of: rows.rows[0].id)
            rows.setAmount(1, of: rows.rows[0].id)
        }

        let editor = RuleEditorModel(nil, engine: temporary.client)
        editor.addCondition(.location)
        var alerts = AlertRows(editor.alerts, kind: .any)
        alerts.setForm(.before(.hours), of: alerts.rows[0].id)
        alerts.setAmount(2, of: alerts.rows[0].id)
        editor.alerts = alerts.specs
        #expect(await editor.save())

        // What the engine holds.
        let dayBefore = AlertSpecView.onDay(daysBefore: 1, minuteOfDay: 540)
        let stored = try engine.alertSettings()
        #expect(stored.appDefaults.allDay == [dayBefore])
        #expect(stored.rules.count == 1)
        #expect(stored.rules[0].calendarIds == nil)
        #expect(stored.rules[0].conditions == [.hasLocation(value: true)])
        #expect(stored.rules[0].action == .add)
        #expect(stored.rules[0].alerts == [.before(minutes: 120)])
        #expect(stored.rules[0].enabled)
        let calendars = try engine.calendars()
        #expect(
            calendars.first { $0.id == meetings }?.defaultAlerts
                == AlertDefaultsView(
                    timed: [.before(minutes: 10), .before(minutes: 5)], allDay: [dayBefore]))
        #expect(
            calendars.first { $0.id == personal }?.defaultAlerts
                == AlertDefaultsView(timed: [.before(minutes: 60)], allDay: [dayBefore]))
        #expect(commands.notice == nil)

        // What events get from it.
        func effectiveAlerts(in calendar: String, location: String?, allDay: Bool = false) throws
            -> [AlertSpecView]
        {
            let context = DateContext.test()
            let day = Day(year: 2027, month: 3, day: 10)
            let start = allDay ? context.start(of: day).ms : context.date(on: day, hour: 9).ms
            let end = allDay ? context.start(of: day + 1).ms : start + 3_600_000
            var draft = try engine.draftForNewEvent(startMs: start, endMs: end, allDay: allDay)
            draft.calendarId = calendar
            draft.title = "Test \(UUID())"
            draft.location = location
            let id = try engine.saveEvent(draft: draft, scope: .allEvents)
            let saved = try #require(
                try engine.occurrences(startMs: start, endMs: end).first { $0.eventId == id })
            return try engine.eventDetail(eventId: id, key: saved.key).effectiveAlerts
        }
        #expect(
            try Set(effectiveAlerts(in: meetings, location: nil))
                == [.before(minutes: 10), .before(minutes: 5)])
        #expect(
            try Set(effectiveAlerts(in: meetings, location: "Room 1"))
                == [.before(minutes: 120), .before(minutes: 10), .before(minutes: 5)])
        #expect(
            try Set(effectiveAlerts(in: personal, location: "Park"))
                == [.before(minutes: 120), .before(minutes: 60)])
        #expect(try effectiveAlerts(in: personal, location: nil, allDay: true) == [dayBefore])
    }

    @Test func rulesAreReorderedSwitchedAndDeleted() async throws {
        let temporary = try TemporaryEngine()
        for name in ["C", "B", "A"] {
            _ = try temporary.engine.saveAlertRule(rule: .test(name: name))
        }
        let model = AlertSettingsModel(commands: SettingsCommands(engine: temporary.client))
        await model.load()
        func stored() throws -> String {
            try temporary.engine.alertSettings().rules.map(\.name).joined()
        }
        #expect(model.rules.map(\.name) == ["A", "B", "C"])
        let ids = model.rules.map(\.id)

        await model.move([ids[2]], before: ids[0])
        #expect(try stored() == "CAB")
        await model.move(ruleID: ids[2], by: 1)
        #expect(try stored() == "ACB")
        await model.move(ruleID: ids[0], by: -1)
        #expect(try stored() == "ACB")
        await model.setEnabled(false, ruleID: ids[1])
        #expect(try temporary.engine.alertSettings().rules.map(\.enabled) == [true, true, false])
        await model.delete(ruleID: ids[0])
        #expect(try stored() == "CB")
        #expect(model.rules == (try temporary.engine.alertSettings().rules))
    }

    /// The rule editor allows midnight as the end of a span, which the engine writes as 1440.
    @Test func everyKindOfConditionIsGoing() async throws {
        let temporary = try TemporaryEngine()
        let editor = RuleEditorModel(nil, engine: temporary.client)
        for kind in ConditionKind.allCases { editor.addCondition(kind) }
        for row in editor.conditions {
            switch row.condition {
            case .titleContains: editor.setCondition(.titleContains(text: "x"), of: row.id)
            case .timeOfDay:
                editor.setCondition(.timeOfDay(fromMinute: 0, toMinute: 1440), of: row.id)
            default: break
            }
        }
        #expect(await editor.save())
        #expect(try temporary.engine.alertSettings().rules[0].conditions == editor.rule.conditions)
    }
}
