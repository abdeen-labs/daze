import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct MenuBarAgendaTests {
    let bench = AlertBench()

    private func agenda(at now: Date) throws -> MenuBarAgenda {
        MenuBarAgenda(
            try bench.engine.occurrences(startMs: bench.at(0).ms, endMs: bench.at(0, day: 2).ms),
            nowMs: now.ms, in: bench.context)
    }

    @Test func listsWhatIsLeft() throws {
        for (title, hour) in [("Early", 8), ("Now", 10), ("Late", 15)] {
            try bench.add(title, at: bench.at(hour))
        }
        for index in 0..<5 { try bench.add("Next \(index)", at: bench.at(9 + index, day: 1)) }
        let agenda = try agenda(at: bench.at(10, 30))
        #expect(agenda.today.map(\.title) == ["Now", "Late"])
        #expect(agenda.moreToday == 0)
        #expect(agenda.tomorrow.map(\.title) == ["Next 0", "Next 1", "Next 2"])
    }

    @Test func countsWhatDoesNotFit() throws {
        for index in 0..<9 { try bench.add("Event \(index)", at: bench.at(10 + index)) }
        let agenda = try agenda(at: bench.at(9))
        #expect(agenda.today.count == MenuBarAgenda.mostTimed)
        #expect(agenda.moreToday == 3)
    }

    @Test func saysWhenAnEventInProgressEnds() throws {
        let id = try bench.add("Party", at: bench.at(21), minutes: 300)
        let party = try bench.occurrence(id)
        func time(_ now: Date) -> String {
            MenuBarAgenda.time(of: party, nowMs: now.ms, in: bench.context)
                .replacing("\u{202F}", with: " ")
        }
        #expect(time(bench.at(20)) == "9:00 PM")
        #expect(time(bench.at(22)) == "Until Thu")
        #expect(time(bench.at(1, day: 1)) == "Until 2:00 AM")
        // Already under way, so it isn't one of tomorrow's events.
        #expect(try agenda(at: bench.at(22)).tomorrow.isEmpty)
    }

    @Test func showingAnEventOpensItsDetails() async throws {
        let model = await AppModel.started()
        let party = try #require(model.occurrences.first { $0.title == "New Year party" })
        model.movePeriod(by: 3)
        model.show(eventID: party.eventId, key: party.key, startMs: party.startMs)
        #expect(await model.wait { $0.openDetail?.occurrenceID == party.id })
        #expect(model.selectedOccurrenceID == party.id)
        #expect(model.periodDays.contains(party.days(in: model.clock.context).lowerBound))
    }
}
