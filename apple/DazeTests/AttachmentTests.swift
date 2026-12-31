import DazeFFI
import Foundation
import Testing

@testable import Daze

/// Tests for adding and removing event link attachments.
@MainActor
struct AttachmentTests {
    private static let notes = AttachmentView(
        url: "https://files.example.com/critique", title: "Critique notes")

    private func form(_ bench: GoogleBench) throws -> EventForm {
        let (id, key) = ("g-critique", "2027-01-13")
        return EventForm(
            draft: try bench.engine.draftForEditing(eventId: id, key: key),
            existing: .init(
                detail: try bench.engine.eventDetail(eventId: id, key: key),
                more: try bench.engine.eventMore(eventId: id, key: key)),
            isRecurring: true, calendars: bench.model.calendars, context: .test())
    }

    private func newForm(_ bench: GoogleBench) -> EventForm {
        var draft = EventFormTests.draft()
        draft.calendarId = "g-alex"
        return EventForm(
            draft: draft, isRecurring: false, calendars: bench.model.calendars, context: .test())
    }

    @Test func aChangedListIsSentInFull() async throws {
        let form = try form(await GoogleBench())
        form.attachments.newLink = " docs.example.com/plan "
        form.attachments.newName = " Plan "
        form.attachments.add()
        #expect(!form.attachments.hasTyped)
        let plan = AttachmentView(url: "https://docs.example.com/plan", title: "Plan")
        #expect(form.extras.attachments == [Self.notes, plan])
        form.attachments.remove(0)
        #expect(form.extras.attachments == [plan])
    }

    @Test func undoingAChangeLeavesNothingToSave() async throws {
        let form = try form(await GoogleBench())
        form.attachments.newLink = "https://example.com"
        form.attachments.add()
        #expect(form.isChanged)
        form.attachments.remove(try #require(form.attachments.items.last).id)
        #expect(form.extras.attachments == nil && !form.isChanged)

        form.attachments.remove(0)
        #expect(form.extras.attachments == [])
        form.attachments.newLink = "https://FILES.example.com/critique"
        form.attachments.add()
        #expect(
            form.extras.attachments == nil && !form.isChanged,
            "Re-adding the removed URL restores its original title")
    }

    @Test func aRemovedFileCanComeBackWithAnotherName() {
        var edits = AttachmentEdits([
            Self.notes, AttachmentView(url: "https://example.com/b", title: "B"),
        ])
        edits.remove(0)
        edits.newLink = Self.notes.url
        edits.newName = "Notes"
        edits.add()
        #expect(edits.changed?.map(\.title) == ["Notes", "B"])
    }

    @Test func twoAttachmentsWithOneLinkAreRemovedOneAtATime() {
        let copies = ["First", "Second"].map {
            AttachmentView(url: "https://example.com/a", title: $0)
        }
        var edits = AttachmentEdits(copies)
        edits.remove(edits.items[0].id)
        #expect(edits.changed == [copies[1]])
    }

    @Test(arguments: ["javascript:alert(1)", "ftp://example.com/a", "two words", "file"])
    func onlyWebLinksAreAttached(link: String) {
        var edits = AttachmentEdits([])
        edits.newLink = link
        edits.add()
        #expect(edits.problem != nil && edits.items.isEmpty)
        #expect(edits.newLink == link, "Invalid link input is preserved for editing")
        edits.newLink = "https://example.com"
        #expect(edits.problem == nil)
    }

    @Test func aLinkIsAttachedOnceAndTwentyFiveAreTheMost() {
        let views = (1..<AttachmentEdits.most).map {
            AttachmentView(url: "https://example.com/\($0)", title: nil)
        }
        var edits = AttachmentEdits(views)
        func attach(_ link: String) -> Bool {
            edits.newLink = link
            return edits.add()
        }
        #expect(!attach("HTTPS://Example.com/3"))
        // URL paths are case-sensitive and treated as distinct attachments.
        #expect(attach("https://example.com/A"))
        #expect(!attach("https://example.com/a"))
        #expect(edits.items.count == 25)
        edits.remove(0)
        #expect(attach("https://example.com/a"))
    }

    @Test func aTypedLinkIsAttachedOnSaveOrFlagged() async {
        let form = newForm(await GoogleBench())
        form.attachments.newName = "Menu"
        #expect(form.isChanged)
        #expect(
            form.checkForSaving() == .attachments,
            "A title without a URL is not a valid attachment")
        #expect(form.problem(in: .attachments) != nil)
        form.attachments.newLink = "example.com/menu"
        #expect(form.checkForSaving() == nil)
        #expect(
            form.extras.attachments
                == [AttachmentView(url: "https://example.com/menu", title: "Menu")])
    }

    @Test func aCalendarWithoutAttachmentsDropsThem() async {
        let form = newForm(await GoogleBench())
        form.attachments.newLink = "example.com/menu"
        form.attachments.add()
        form.attachments.newLink = "not a link"
        #expect(form.checkForSaving() == .attachments)
        form.calendarID = "work"
        #expect(!form.showsAttachments)
        #expect(form.checkForSaving() == nil)
        #expect(form.extras.attachments == nil)
    }

    @Test func aRefusalByTheEngineIsShownWithTheAttachments() async {
        let form = newForm(await GoogleBench())
        form.attachments.newLink = "https://example.com"
        form.attachments.add()
        form.saveFailed(
            DazeError.InvalidInput(message: "too many", field: .attachments), scope: .allEvents)
        #expect(form.problem(in: .attachments) != nil && form.problem(in: .form) == nil)
    }

    @Test func aConflictListsFilesOnLinesOfTheirOwn() {
        func text(_ text: String) -> ConflictValueView {
            ConflictValueView(text: text, time: nil, repeat: nil)
        }
        let plan = "Plan, final (https://example.com/a)"
        let sides = ProblemWording(context: .test()).sides(
            of: ConflictFieldView(
                field: .attachments, mine: text("\(plan)\nhttps://example.com/b"),
                theirs: text(plan)))
        #expect(
            sides.mine.lines == [
                .init(text: plan), .init(text: "https://example.com/b", isOnlyHere: true),
            ])
        #expect(sides.theirs.lines == [.init(text: plan)])
    }
}
