import DazeFFI
import Foundation
import Testing

@testable import Daze

/// When the app asks before emailing the other people on an event, and copies without them.
@MainActor
struct EmailingGuestsTests {
    private func occurrence(_ id: String, in bench: GoogleBench) throws -> OccurrenceView {
        try #require(bench.model.occurrences.first { $0.eventId == id })
    }

    /// Waits for a question that offers `answers`, then answers it.
    private func answer(
        _ answer: EditPrompter.Answer?, outOf answers: [EditPrompter.Answer], in bench: GoogleBench
    ) async {
        #expect(await bench.model.wait { $0.prompter.offered == answers })
        bench.model.prompter.respond(answer)
    }

    private static let emailing: [EditPrompter.Answer] = [
        .proceed(emailing: false), .proceed(emailing: true),
    ]
    private static let scopes: [EditPrompter.Answer] = [
        .scope(.thisEvent), .scope(.thisAndFollowing), .scope(.allEvents),
    ]

    @Test(arguments: [false, true])
    func draggingAnEventWithGuestsEmailsThemOnlyWhenChosen(emailing: Bool) async throws {
        let bench = await GoogleBench()
        let event = try occurrence("g-allhands", in: bench)
        async let isSaved = bench.model.shift(event, startBy: 30, endBy: 30)
        await answer(.proceed(emailing: emailing), outOf: Self.emailing, in: bench)
        #expect(await isSaved)
        #expect(bench.engine.emailed == (emailing ? ["g-allhands"] : []))
        #expect(
            await bench.model.wait { model in
                model.occurrences.contains {
                    $0.eventId == "g-allhands" && $0.startMs == event.startMs + 30 * 60_000
                }
            })
    }

    @Test func cancelingTheEmailQuestionLeavesTheEventAlone() async throws {
        let bench = await GoogleBench()
        let event = try occurrence("g-allhands", in: bench)
        async let isSaved = bench.model.shift(event, startBy: 30, endBy: 30)
        await answer(nil, outOf: Self.emailing, in: bench)
        #expect(await !isSaved)
        let now = try bench.engine.occurrences(startMs: event.startMs, endMs: event.endMs)
        #expect(now.contains(event))
    }

    @Test func draggingSomeoneElsesInvitationAsksOnlyWhichEvents() async throws {
        let bench = await GoogleBench()
        let event = try occurrence("g-critique", in: bench)
        async let isSaved = bench.model.shift(event, startBy: 30, endBy: 30)
        await answer(.scope(.thisEvent), outOf: Self.scopes, in: bench)
        #expect(await isSaved)
        #expect(bench.model.prompter.offered == nil)
        #expect(bench.engine.emailed.isEmpty)
    }

    @Test func deletingAsksOnceWhetherToEmail() async throws {
        let bench = await GoogleBench()
        bench.model.delete(try occurrence("g-allhands", in: bench))
        await answer(.proceed(emailing: false), outOf: Self.emailing, in: bench)
        #expect(
            await bench.model.wait { !$0.occurrences.contains { $0.eventId == "g-allhands" } })
        #expect(bench.model.prompter.offered == nil)
        #expect(bench.engine.emailed.isEmpty)
    }

    @Test func deletingARepeatingInvitationAsksWhichEventsAndThenWhetherToEmail() async throws {
        let bench = await GoogleBench()
        bench.model.delete(try occurrence("g-critique", in: bench))
        await answer(.scope(.allEvents), outOf: Self.scopes, in: bench)
        await answer(.proceed(emailing: true), outOf: Self.emailing, in: bench)
        #expect(
            await bench.model.wait { !$0.occurrences.contains { $0.eventId == "g-critique" } })
        #expect(bench.engine.emailed == ["g-critique"])
    }

    @Test func deletingAnEventWithoutGuestsOnlyConfirms() async throws {
        let bench = await GoogleBench()
        bench.model.delete(try occurrence("g-press", in: bench))
        await answer(nil, outOf: [.proceed(emailing: false)], in: bench)
        #expect(bench.model.occurrences.contains { $0.eventId == "g-press" })
    }

    // iCloud tells them whatever the app does, so the only choice is whether to go ahead.
    @Test func aChangeThatAlwaysTellsOthersOffersNoEmailChoice() async throws {
        let prompter = EditPrompter()
        let notice = NoticeView(audience: .guests, isOptional: false)
        let asking = Task {
            await prompter.approval(for: .save, title: "", isRecurring: false) { _ in notice }
        }
        while prompter.offered == nil { await Task.yield() }
        #expect(prompter.offered == [.proceed(emailing: false)])
        prompter.respond(nil)
        #expect(await asking.value == nil)
    }

    // MARK: Copies

    @Test(arguments: [false, true])
    func aCopyOfAnInvitationHasNoGuestsAndOpensInTheEditor(replacing: Bool) async throws {
        let bench = await GoogleBench()
        let event = try occurrence("g-critique", in: bench)
        let copying = try #require(bench.model.copyWithoutGuests(event))
        await answer(
            .scope(.allEvents), outOf: [.scope(.thisEvent), .scope(.allEvents)], in: bench)
        await answer(
            .copy(replacing: replacing), outOf: [.copy(replacing: false), .copy(replacing: true)],
            in: bench)
        await copying.value
        let request = try #require(bench.model.editorRequest)
        #expect(request.draft.eventId != "g-critique")
        #expect(request.draft.title == "Design critique")
        #expect(request.isRecurring)
        #expect(request.existing?.detail.attendees.isEmpty == true)
        #expect(
            await bench.model.wait { model in
                model.occurrences.contains { $0.eventId == "g-critique" } != replacing
            })
        #expect(bench.engine.emailed.isEmpty)
    }

    @Test func cancelingACopyMakesNone() async throws {
        let bench = await GoogleBench()
        let titles = bench.model.occurrences.map(\.title)
        let event = try occurrence("g-critique", in: bench)
        let copying = try #require(bench.model.copyWithoutGuests(event))
        await answer(
            .scope(.thisEvent), outOf: [.scope(.thisEvent), .scope(.allEvents)], in: bench)
        await answer(nil, outOf: [.copy(replacing: false), .copy(replacing: true)], in: bench)
        await copying.value
        #expect(bench.model.editorRequest == nil)
        #expect(bench.model.occurrences.map(\.title) == titles)
    }

    @Test func aCopyOfYourOwnEventAsksNothing() async throws {
        let bench = await GoogleBench()
        let event = try occurrence("g-allhands", in: bench)
        await bench.model.copyWithoutGuests(event)?.value
        #expect(bench.model.editorRequest?.draft.title == "All hands")
        #expect(bench.model.editorRequest?.draft.eventId != "g-allhands")
        #expect(bench.model.occurrences.contains { $0.eventId == "g-allhands" })
    }

    @Test func theEditorSaysWhenChangesStayPrivate() async throws {
        let bench = await GoogleBench()
        for (id, isPrivate) in [("g-critique", true), ("g-allhands", false), ("g-press", false)] {
            bench.model.editorRequest = nil
            bench.model.edit(try occurrence(id, in: bench))
            #expect(await bench.model.wait { $0.editorForm != nil })
            #expect(bench.model.editorForm?.changesStayPrivate == isPrivate, "\(id)")
        }
    }
}
