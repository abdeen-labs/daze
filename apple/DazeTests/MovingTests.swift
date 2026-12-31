import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct MovingTests {
    private static func form(isRecurring: Bool = false) -> EventForm {
        var plain = CalendarView.sample(
            id: "icloud", source: .iCloud, name: "Family", color: "#1A73E8")
        plain.capabilities.editEvents = true
        return EventForm(
            draft: EventFormTests.draft(id: "event"), isRecurring: isRecurring,
            calendars: [
                .sample(id: "home", source: .local, name: "Home", color: "#33B679"), plain,
                .sample(id: "feed", source: .link, name: "Feed", color: "#1A73E8"),
            ], context: .test())
    }

    @Test func anEventCanMoveToEveryCalendarThatTakesEvents() {
        let form = Self.form(isRecurring: true)
        #expect(form.availableCalendars.map(\.id) == ["home", "icloud"])
        #expect(form.pendingMove == nil)
        form.calendarID = "icloud"
        #expect(form.pendingMove?.destinationID == "icloud")
        #expect(form.scopes == [.thisAndFollowing, .allEvents])
    }

    @Test func aCalendarThatCannotHoldTheEventIsNamed() throws {
        let form = Self.form()
        form.calendarID = "icloud"
        form.saveFailed(
            DazeError.InvalidInput(message: "x", field: .calendar), scope: .allEvents)
        #expect(try #require(form.problem(in: .form)).contains("Family"))
    }

    @Test func mergingMovesTheEventsAndDeletesTheCalendar() async throws {
        let temporary = try TemporaryEngine()
        let engine = temporary.engine
        let old = try engine.createLocalCalendar(name: "Old", color: "#1A73E8")
        let new = try engine.createLocalCalendar(name: "New", color: "#33B679")
        var draft = EventFormTests.draft()
        draft.calendarId = old.id
        _ = try engine.saveEvent(draft: draft, scope: .allEvents)

        let commands = SettingsCommands(engine: temporary.client)
        await commands.merge(old.id, into: new.id)
        #expect(commands.notice == nil)
        #expect(try !engine.calendars().contains { $0.id == old.id })
        #expect(try engine.merges().isEmpty)
        let day = DateContext.test().instants(
            in: EventFormTests.tuesday..<EventFormTests.tuesday + 1)
        let shown = try engine.occurrences(startMs: day.lowerBound, endMs: day.upperBound)
        #expect(shown.map(\.calendarId) == [new.id])
    }

    @Test func mergingAcrossAccountsSaysWhatStays() {
        let google = CalendarView.sample(
            id: "g", source: .google, name: "Launch", color: "#1A73E8")
        let local = CalendarView.sample(id: "l", source: .local, name: "Home", color: "#33B679")
        #expect(MoveWording.warning(merging: google, into: local).contains("guests"))
        #expect(!MoveWording.warning(merging: google, into: google).contains("guests"))
    }

    @Test func theNoteSaysOnlyWhatChanges() {
        #expect(MoveWording.note(for: []) == nil)
        #expect(
            MoveWording.note(for: [.cancelsForGuests, .losesColor])
                == "Guests are removed and notified that the event is canceled. Event color is removed."
        )
        let stuck = MoveWording.explanation(StuckEventsView(withOthers: 1, unsupported: 3))
        #expect(
            stuck
                == "1 event with guests stayed in this calendar to avoid canceling or declining it. 3 events couldn’t be moved."
        )
    }
}
