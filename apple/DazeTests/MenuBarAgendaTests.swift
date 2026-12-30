import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct MenuBarAgendaTests {
    let bench = AlertBench()

    private func agenda(at now: Date, days: Int = 2) throws -> MenuBarAgenda {
        MenuBarAgenda(
            try bench.engine.occurrences(startMs: bench.at(0).ms, endMs: bench.at(0, day: 7).ms),
            nowMs: now.ms, days: days, in: bench.context)
    }

    @Test func listsWhatIsLeft() throws {
        for (title, hour) in [("Early", 8), ("Now", 10), ("Late", 15)] {
            try bench.add(title, at: bench.at(hour))
        }
        for index in 0..<5 { try bench.add("Next \(index)", at: bench.at(9 + index, day: 1)) }
        let agenda = try agenda(at: bench.at(10, 30))
        #expect(agenda.today.map(\.title) == ["Now", "Late"])
        #expect(agenda.moreToday == 0)
        #expect(agenda.later.map(\.day) == [bench.day + 1])
        #expect(agenda.later.first?.events.map(\.title) == ["Next 0", "Next 1", "Next 2"])
        #expect(agenda.later.first?.more == 2)
    }

    @Test func listsAsManyDaysAsAsked() throws {
        for offset in [0, 1, 3, 6, 7] {
            try bench.add("Day \(offset)", at: bench.at(12, day: offset))
        }
        func later(_ days: Int) throws -> [String] {
            try agenda(at: bench.at(9), days: days).later.flatMap(\.events).map(\.title)
        }
        #expect(try later(1) == [])
        #expect(try later(2) == ["Day 1"])
        #expect(try later(3) == ["Day 1"])
        #expect(try later(7) == ["Day 1", "Day 3", "Day 6"])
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
        #expect(try agenda(at: bench.at(22)).later.isEmpty)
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
