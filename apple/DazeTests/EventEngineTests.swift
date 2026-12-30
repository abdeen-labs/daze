import DazeFFI
import Foundation
import Synchronization
import Testing

@testable import Daze

/// The editor's form against the real engine: what it sends is accepted and comes back.
@MainActor
final class EventEngineTests {
    private final class MemorySecrets: SecretStore {
        private let values = Mutex<[String: Data]>([:])
        func get(key: String) throws -> Data? { values.withLock { $0[key] } }
        func set(key: String, value: Data) throws { values.withLock { $0[key] = value } }
        func delete(key: String) throws { values.withLock { $0[key] = nil } }
    }

    private let context = DateContext.test()
    private let tuesday = EventFormTests.tuesday
    private let folder: URL
    private let engine: DazeEngine
    private let calendar: CalendarView

    init() throws {
        folder = FileManager.default.temporaryDirectory
            .appending(path: "DazeTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        engine = try DazeEngine.open(
            config: EngineConfig(
                databasePath: folder.appending(path: "test.sqlite").path,
                deviceZone: "America/New_York"),
            secrets: MemorySecrets())
        calendar = try engine.createLocalCalendar(name: "Test", color: "#33B679")
    }

    isolated deinit {
        try? FileManager.default.removeItem(at: folder)
    }

    private func form(_ draft: EventDraft, isRecurring: Bool = false) throws -> EventForm {
        EventForm(
            draft: draft, isRecurring: isRecurring, calendars: try engine.calendars(),
            context: context)
    }

    private func newForm() throws -> EventForm {
        let start = context.date(on: tuesday, hour: 9).ms
        let form = try form(
            engine.draftForNewEvent(startMs: start, endMs: start + 3_600_000, allDay: false))
        form.title = "Lunch"
        form.calendarID = calendar.id
        return form
    }

    private func occurrences(days: Int = 60) throws -> [OccurrenceView] {
        let range = context.instants(in: tuesday - 7..<tuesday + days)
        return try engine.occurrences(startMs: range.lowerBound, endMs: range.upperBound)
    }

    private func reopen(_ occurrence: OccurrenceView) throws -> EventForm {
        try form(
            engine.draftForEditing(eventId: occurrence.eventId, key: occurrence.key),
            isRecurring: occurrence.isRecurring)
    }

    @Test(arguments: RepeatPreset.allCases)
    func presetsComeBackAsThemselves(preset: RepeatPreset) throws {
        let new = try newForm()
        new.repeatChoice = .preset(preset)
        new.repeatEnd = .count(occurrences: 4)
        _ = try engine.saveEvent(draft: new.draft, scope: .allEvents)
        let first = try #require(try occurrences().first)
        let form = try reopen(first)
        #expect(form.repeatChoice == .preset(preset))
        #expect(form.repeatEnd == .count(occurrences: 4))
        #expect(!form.isChanged)
    }

    @Test func movingAWeeklySeriesTakesItsRuleAlong() throws {
        let new = try newForm()
        new.repeatChoice = .preset(.weekly)
        _ = try engine.saveEvent(draft: new.draft, scope: .allEvents)
        let form = try reopen(try #require(try occurrences().first))
        form.setStart(form.start + 1440)
        _ = try engine.saveEvent(draft: form.draft, scope: .allEvents)
        let moved = try occurrences()
        #expect(moved.count > 3)
        #expect(moved.allSatisfy { context.day(atMs: $0.startMs).weekday == 4 })
        #expect(try reopen(moved[1]).repeatChoice == .preset(.weekly))
    }

    @Test func everyOfferedScopeIsAccepted() throws {
        let changes: [(EventForm) -> Void] = [
            { $0.title = "Dinner" }, { $0.setStart($0.start + 1440) }, { $0.setAllDay(true) },
            { $0.repeatChoice = .preset(.daily) }, { $0.repeatChoice = .never },
        ]
        for change in changes {
            for scope in [EditScope.thisEvent, .thisAndFollowing, .allEvents] {
                let new = try newForm()
                new.repeatChoice = .preset(.weekly)
                let id = try engine.saveEvent(draft: new.draft, scope: .allEvents)
                let second = try #require(try occurrences().filter { $0.eventId == id }.dropFirst().first)
                let form = try reopen(second)
                change(form)
                if form.scopes.contains(scope) {
                    _ = try engine.saveEvent(draft: form.draft, scope: scope)
                } else {
                    #expect(throws: DazeError.self) {
                        try engine.saveEvent(draft: form.draft, scope: scope)
                    }
                }
            }
        }
    }

    @Test func oneOccurrenceCannotGoBackToDefaultAlerts() throws {
        let new = try newForm()
        new.repeatChoice = .preset(.weekly)
        new.setAlertChoice(.custom)
        _ = try engine.saveEvent(draft: new.draft, scope: .allEvents)
        let form = try reopen(try #require(try occurrences().first))
        form.setAlertChoice(.standard)
        do {
            _ = try engine.saveEvent(draft: form.draft, scope: .thisEvent)
            Issue.record("expected a refusal")
        } catch {
            form.saveFailed(error, scope: .thisEvent)
        }
        #expect(form.problem(in: .alerts) != nil)
        #expect(form.problem(in: .form) == nil)
    }

    @Test func everythingElseComesBack() throws {
        let new = try newForm()
        new.location = "Corner Café"
        new.notes = "Bring the menu"
        new.url = "example.com"
        new.availability = .free
        new.setStartZone("Asia/Tokyo")
        new.setAlertChoice(.custom)
        let id = try engine.saveEvent(draft: new.draft, scope: .allEvents)
        let saved = try #require(try occurrences().first { $0.eventId == id })
        let draft = try reopen(saved).draft
        #expect(draft.time == new.draft.time)
        #expect(draft.url == "https://example.com")
        #expect(draft.alerts == new.draft.alerts)
        #expect((draft.location, draft.notes) == (new.draft.location, new.draft.notes))
        #expect(draft.availability == .free)
        #expect(try engine.eventDetail(eventId: id, key: saved.key).time == new.draft.time)
    }
}
