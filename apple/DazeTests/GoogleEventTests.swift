import DazeFFI
import Foundation
import Testing

@testable import Daze

/// The editor's rules for what a Google event has beyond an ordinary one, and replies.
@MainActor
struct GoogleEventTests {
    private func form(_ bench: GoogleBench, _ id: String, key: String) throws -> EventForm {
        let engine = bench.engine
        return EventForm(
            draft: try engine.draftForEditing(eventId: id, key: key),
            existing: .init(
                detail: try engine.eventDetail(eventId: id, key: key),
                more: try engine.eventMore(eventId: id, key: key)),
            isRecurring: true, calendars: bench.model.calendars, context: .test())
    }

    private func newForm(_ bench: GoogleBench, calendar: String) -> EventForm {
        var draft = EventFormTests.draft()
        draft.calendarId = calendar
        return EventForm(
            draft: draft, isRecurring: false, calendars: bench.model.calendars, context: .test())
    }

    @Test func anUntouchedEventSendsNothingExtra() async throws {
        let form = try form(await GoogleBench(), "g-critique", key: "2027-01-13")
        #expect(form.extras == EventExtras())
        #expect(!form.isChanged)
        #expect(form.draft == form.original)
    }

    @Test func thePersonAndTheOrganizerCantBeUninvited() async throws {
        let form = try form(await GoogleBench(), "g-critique", key: "2027-01-13")
        #expect(form.fixedGuests.compactMap(\.name) == ["Priya Raman", "Alex Rivera"])
        #expect(!form.guests.contains { $0.view.isSelf || $0.view.isOrganizer })
        // Inviting them again is nothing new either.
        form.newGuest = "PRIYA@example.com"
        #expect(form.addGuest())
        #expect(form.extras.guests == nil)
    }

    @Test func onlyAChangedGuestListIsSentAndThenInFull() async throws {
        let form = try form(await GoogleBench(), "g-critique", key: "2027-01-13")
        form.newGuest = " sam@example.com "
        #expect(form.addGuest())
        form.removeGuest("jordan@example.com")
        #expect(
            form.extras.guests?.map(\.email) == [
                "morgan@example.com", "sam@example.com", "studio-2@resource.example.com",
            ])
        #expect(form.extras.guests?.map(\.isOptional) == [true, false, false])
        // Back to how it was.
        form.removeGuest("sam@example.com")
        form.newGuest = "Jordan@example.com"
        form.addGuest()
        #expect(form.guests.first { $0.id == "jordan@example.com" }?.view.rsvp == .tentative)
        #expect(!form.isChanged)
    }

    @Test func aTypedAddressIsInvitedOnSaveOrFlagged() async {
        let form = newForm(await GoogleBench(), calendar: "g-alex")
        form.newGuest = "sam"
        #expect(form.checkForSaving() == .guests)
        #expect(form.problem(in: .guests) != nil)
        form.newGuest = "sam@example.com"
        #expect(form.problem(in: .guests) == nil)
        #expect(form.checkForSaving() == nil)
        #expect(form.extras.guests?.map(\.email) == ["sam@example.com"])
    }

    @Test func aMistypedGuestDoesNotBlockSavingWhereGuestsAreNotOffered() async {
        let form = newForm(await GoogleBench(), calendar: "g-alex")
        form.newGuest = "sam"
        #expect(form.checkForSaving() == .guests)
        form.calendarID = "work"
        #expect(form.checkForSaving() == nil)
    }

    @Test func notEmailingGuestsIsSaidEvenWhenOnlyTheTitleChanges() async throws {
        let bench = await GoogleBench()
        let form = try form(bench, "g-critique", key: "2027-01-13")
        form.title = "Critique"
        form.notifiesGuests = false
        #expect(form.extras.notifyGuests == false)
        #expect(form.extras.guests == nil)
        // With no guests there is nobody to email.
        let alone = newForm(bench, calendar: "g-alex")
        #expect(!alone.asksAboutEmails)
    }

    @Test func theVideoCallIsAskedForOnceAndCanBeTakenOff() async throws {
        let bench = await GoogleBench()
        let new = newForm(bench, calendar: "g-alex")
        new.hasMeeting = true
        #expect(new.extras.meeting == true)
        let existing = try form(bench, "g-critique", key: "2027-01-13")
        existing.hasMeeting = false
        #expect(existing.extras.meeting == false)
        // One that Google is still making counts as there.
        let pending = try form(bench, "g-allhands", key: "2027-01-14")
        #expect(pending.hasMeeting)
        #expect(pending.extras.meeting == nil)
    }

    @Test func aCalendarWithoutGuestsOrCallsDropsThem() async {
        let form = newForm(await GoogleBench(), calendar: "g-alex")
        form.newGuest = "sam@example.com"
        form.addGuest()
        form.hasMeeting = true
        form.visibility = .private
        form.kind = .focusTime
        form.calendarID = "work"
        #expect(!form.showsGuests && !form.showsMeeting && !form.showsVisibility)
        #expect(form.extras == EventExtras())
        #expect(form.draft.visibility == form.original.visibility)
    }

    @Test func visibilityIsLeftAloneUntilItIsChanged() async {
        let form = newForm(await GoogleBench(), calendar: "g-alex")
        #expect(form.draft.visibility == nil)
        form.visibility = .private
        #expect(form.draft.visibility == .private)
        form.visibility = .default
        #expect(form.draft.visibility == nil)
    }

    @Test func aNewKindOfEventCarriesItsSettingsAndNoGuests() async {
        let form = newForm(await GoogleBench(), calendar: "g-alex")
        form.newGuest = "sam@example.com"
        form.addGuest()
        form.kind = .outOfOffice
        form.kindSettings.decline = .newConflicts
        form.kindSettings.message = "Back Monday."
        #expect(form.extras.guests == nil)
        #expect(
            form.extras.details
                == .outOfOffice(decline: .newConflicts, declineMessage: "Back Monday."))
        form.setAllDay(true)
        #expect(form.checkForSaving() == .time)
        form.kind = .workingLocation
        #expect(form.checkForSaving() == nil)
        form.setLastDay(form.firstDay + 1)
        #expect(form.checkForSaving() == .time)
    }

    @Test func anExistingKindStaysAndOnlyItsChangedSettingsAreSent() async throws {
        let form = try form(await GoogleBench(), "g-focus", key: "2027-01-15")
        #expect(!form.canChooseKind)
        #expect(form.extras.details == nil)
        form.kindSettings.doNotDisturb = false
        #expect(
            form.extras.details
                == .focusTime(
                    decline: .newConflicts, declineMessage: "Focused work until noon.",
                    doNotDisturb: false))
    }

    // MARK: Replies

    @Test func aReplyToARepeatingEventAsksWhichEventsItIsFor() async throws {
        let bench = await GoogleBench()
        let invitation = try #require(
            bench.model.occurrences.first { $0.eventId == "g-critique" })
        bench.model.openDetail = DetailPresentation(
            occurrenceID: invitation.id, anchor: .list(day: bench.model.clock.today))
        let replying = Task { await bench.model.reply(.accepted, to: invitation) }
        #expect(await bench.model.wait { $0.scopePrompter.offered != nil })
        #expect(bench.model.scopePrompter.offered == [.thisEvent, .allEvents])
        // The question would be beneath the popover.
        #expect(bench.model.openDetail == nil)
        bench.model.scopePrompter.respond(.allEvents)
        await replying.value
        #expect(
            bench.engine.googleCalls.last
                == .reply(event: "g-critique", .allEvents, .accepted, comment: nil))
        #expect(
            await bench.model.wait { model in
                model.occurrences.filter { $0.eventId == "g-critique" }
                    .allSatisfy { $0.rsvp == .accepted }
            })
    }

    @Test func cancelingTheQuestionSendsNoReply() async throws {
        let bench = await GoogleBench()
        let invitation = try #require(
            bench.model.occurrences.first { $0.eventId == "g-critique" })
        let calls = await bench.calls {
            let replying = Task { await bench.model.reply(.declined, to: invitation) }
            _ = await bench.model.wait { $0.scopePrompter.offered != nil }
            bench.model.scopePrompter.respond(nil)
            await replying.value
        }
        #expect(calls.isEmpty)
    }
}
