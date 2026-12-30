import CoreLocation
import DazeFFI
import EventKit
import Foundation
import Testing

@testable import Daze

struct SystemReminderBridgeTests {
    let list = FakeReminderList("home", "Home")
    let store: FakeReminderStore
    let bridge: SystemReminderBridge

    init() {
        store = FakeReminderStore(lists: [list])
        bridge = SystemReminderBridge(store: store, patience: .milliseconds(200))
    }

    private func read(_ reminder: FakeReminder) throws -> SystemReminder {
        store.add(reminder)
        return try #require(try bridge.openReminders().first { $0.id == reminder.localID })
    }

    @Test func aDueDateKeepsWhetherItHasATimeAndAZone() throws {
        let dateOnly = try read(FakeReminder("a", "Plants", in: list, day: 13))
        #expect(
            dateOnly.due == SystemDue(year: 2027, month: 1, day: 13, time: nil, timeZone: nil))

        let timed = try read(FakeReminder("b", "Call", in: list, day: 13, hour: 9))
        let nine = SystemDueTime(hour: 9, minute: 0, second: 0)
        #expect(
            timed.due
                == SystemDue(
                    year: 2027, month: 1, day: 13, time: nine, timeZone: "America/New_York"))

        let floating = FakeReminder("c", "Vitamins", in: list, day: 13, hour: 9)
        floating.fields.due?.timeZone = nil
        #expect(try read(floating).due?.timeZone == nil)

        let undated = try read(FakeReminder("d", "Someday", in: list))
        #expect(undated.due == nil)
    }

    /// EventKit raises an exception for a due date of any calendar but the Gregorian one, and
    /// treats an hour of 0 as a time.
    @Test func writesADateWithoutATimeAsJustThat() throws {
        let reminder = FakeReminder("a", "Call", in: list, day: 13, hour: 9)
        store.add(reminder)
        let due = SystemDue(year: 2027, month: 1, day: 20, time: nil, timeZone: nil)
        _ = try bridge.saveReminder(edit: SystemReminderEdit(id: "a", changes: [.due(due: due)]))
        let saved = try #require(reminder.saved.due)
        #expect(saved.calendar?.identifier == .gregorian)
        #expect((saved.year, saved.month, saved.day) == (2027, 1, 20))
        #expect(saved.hour == nil)
        #expect(saved.timeZone == nil)
        #expect(reminder.saved.zone == nil)
    }

    @Test func changesOnlyTheGivenFields() throws {
        let reminder = FakeReminder("a", "Call", in: list, day: 13, hour: 9)
        reminder.fields.text = "Ask for Kim"
        reminder.fields.priority = 7
        store.add(reminder)
        _ = try bridge.saveReminder(
            edit: SystemReminderEdit(id: "a", changes: [.title(text: "Call back")]))
        #expect(reminder.saved.name == "Call back")
        #expect(reminder.saved.text == "Ask for Kim")
        #expect(reminder.saved.priority == 7)
        #expect(reminder.saved.due?.hour == 9)
    }

    /// An alarm tied to a place has a date in EventKit too, and must neither be reported nor
    /// removed as one for a time.
    @Test func leavesAlarmsForAPlaceAlone() throws {
        let time = Date(ms: 1_800_000_000_000)
        let place = EKAlarm(absoluteDate: time)
        place.structuredLocation = EKStructuredLocation(title: "Home")
        let reminder = FakeReminder("a", "Call", in: list, day: 13, hour: 9)
        reminder.fields.alarms = [place, EKAlarm(absoluteDate: time)]
        #expect(try read(reminder).alarmsMs == [time.ms])

        _ = try bridge.saveReminder(
            edit: SystemReminderEdit(
                id: "a", changes: [.removeAlarm(ms: time.ms), .addAlarm(ms: time.ms + 60_000)]))
        #expect(reminder.saved.alarms.contains { $0 === place })
        #expect(
            reminder.saved.alarms.filter { $0 !== place }.map(\.absoluteDate)
                == [time.addingTimeInterval(60)])
    }

    @Test func aSaveThatFailsLeavesNothingBehind() throws {
        let reminder = FakeReminder("a", "Call", in: list)
        store.add(reminder)
        store.failure = CocoaError(.fileWriteUnknown)
        #expect(throws: SystemCalendarError.self) {
            try bridge.saveReminder(
                edit: SystemReminderEdit(id: "a", changes: [.title(text: "Changed")]))
        }
        #expect(reminder.name == "Call")
    }

    @Test(arguments: [FakeReminderStore.Fetching.fails, .hangs])
    func aSearchWithoutAnAnswerIsAnError(fetching: FakeReminderStore.Fetching) {
        store.fetching = fetching
        #expect(throws: SystemCalendarError.self) { try bridge.openReminders() }
    }

    @Test func readsNothingWithoutAccess() {
        store.access = .denied
        #expect(throws: SystemCalendarError.NoAccess) { try bridge.lists() }
        #expect(throws: SystemCalendarError.NoAccess) { try bridge.openReminders() }
    }
}
