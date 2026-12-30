import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct GoogleProblemTests {
    @Test func aConflictNeedsAChoiceForEveryField() throws {
        let fields = [FieldView.time, .location].map {
            ConflictFieldView(
                field: $0, mine: ConflictValueView(text: "a", time: nil, repeat: nil),
                theirs: ConflictValueView(text: "b", time: nil, repeat: nil))
        }
        var choices = ConflictChoices(fields: fields)
        choices.choose(mine: true, for: .time)
        #expect(choices.decision == nil)
        choices.choose(mine: false, for: .location)
        #expect(
            choices.decision == [
                FieldChoice(field: .time, keepMine: true),
                FieldChoice(field: .location, keepMine: false),
            ])
        choices.chooseAll(mine: false)
        #expect(choices.decision?.map(\.keepMine) == [false, false])
    }

    @Test func problemsAreCountedForTheirAccount() async {
        let bench = await GoogleBench()
        #expect(bench.google.problemCount(ofAccount: "studio") == 3)
        #expect(bench.google.problemCount(ofAccount: "home-google") == 0)
    }

    @Test func aSettledProblemLeavesTheListAndTheOthersStay() async {
        let bench = await GoogleBench()
        let settled = await bench.google.settle(2, with: bench.commands) {
            try $0.resolveDeletedEvent(id: 2, restore: true)
        }
        #expect(settled)
        #expect(bench.google.problems.map(\.id) == [1, 3])
        #expect(bench.engine.googleCalls.last == .resolveDeleted(2, restore: true))
    }

    @Test func aProblemIsGoneWhileItsDecisionIsCarriedOut() async {
        let bench = await GoogleBench()
        let (gate, open) = AsyncStream.makeStream(of: Void.self)
        // Holds the engine, so that the decision has to wait.
        let blocker = Task {
            try? await bench.model.engine.run { _ in Thread.sleep(forTimeInterval: 0.2) }
            open.finish()
        }
        let settling = Task {
            await bench.google.settle(3, with: bench.commands) { try $0.retryChange(id: 3) }
        }
        #expect(await bench.model.wait { $0.google.problems.map(\.id) == [1, 2] })
        for await _ in gate {}
        await blocker.value
        #expect(await settling.value)
        #expect(bench.google.problems.map(\.id) == [1, 2])
    }

    @Test func aProblemComesBackWhenTheEngineCantSettleIt() async {
        let bench = await GoogleBench()
        bench.engine.updateGoogle { $0.nextFailure = .Internal(message: "disk") }
        let commands = bench.commands
        let settled = await bench.google.settle(3, with: commands) { try $0.discardChange(id: 3) }
        #expect(!settled)
        #expect(bench.google.problems.map(\.id) == [1, 2, 3])
        #expect(commands.notice != nil)
    }

    // MARK: Wording

    private let wording = ProblemWording(context: .test())

    private func time(_ hour: Int32, zone: String?, repeats: RepeatView) -> ConflictValueView {
        func at(_ hour: Int32) -> LocalDateTime {
            LocalDateTime(year: 2027, month: 1, day: 13, hour: hour, minute: 30)
        }
        return ConflictValueView(
            text: "", time: .timed(start: at(hour), startZone: zone, end: at(hour + 1), endZone: zone),
            repeat: repeats)
    }

    @Test func timesAreInTheEventsOwnZoneAndSayWhetherTheyRepeat() {
        let weekly = RepeatView.rule(
            rule: RepeatRuleView(
                frequency: .weekly, interval: 1, weekdays: [], monthly: .dayOfMonth, end: .never))
        let (mine, theirs) = wording.sides(
            of: ConflictFieldView(
                field: .time, mine: time(10, zone: "America/New_York", repeats: weekly),
                theirs: time(14, zone: "Europe/Berlin", repeats: .none)))
        #expect(
            mine.lines.map(\.text.plainSpaces) == [
                "Wed, Jan 13, 2027", "10:30 AM – 11:30 AM", "Every week on Wednesday",
            ])
        #expect(
            theirs.lines.map(\.text.plainSpaces) == [
                "Wed, Jan 13, 2027", "2:30 PM – 3:30 PM", "Berlin time", "Doesn’t repeat",
            ])
    }

    @Test func anAllDayEventsLastDayIsItsLastDay() {
        func days(_ last: Int32) -> [String] {
            let value = ConflictValueView(
                text: "",
                time: .allDay(
                    start: LocalDate(year: 2027, month: 1, day: 13),
                    end: LocalDate(year: 2027, month: 1, day: last)), repeat: RepeatView.none)
            return wording.mine(of: ConflictFieldView(field: .time, mine: value, theirs: value))
                .lines.map(\.text)
        }
        #expect(days(14) == ["Wed, Jan 13, 2027", "All day"])
        #expect(days(16) == ["Wed, Jan 13, 2027 – Fri, Jan 15, 2027", "All day"])
    }

    @Test func guestsAreListedOneByOneWithTheDifferencesMarked() {
        func text(_ text: String) -> ConflictValueView {
            ConflictValueView(text: text, time: nil, repeat: nil)
        }
        let (mine, theirs) = wording.sides(
            of: ConflictFieldView(
                field: .guests, mine: text("a@example.com, b@example.com"),
                theirs: text("b@example.com, c@example.com (optional)")))
        #expect(
            mine.lines == [
                .init(text: "a@example.com", isOnlyHere: true), .init(text: "b@example.com"),
            ])
        #expect(theirs.lines.last == .init(text: "c@example.com (optional)", isOnlyHere: true))
    }
}
