import DazeFFI
import EventKit
import Foundation
import Testing

@testable import Daze

/// Reminder integration tests against the real engine using `FakeReminderStore`.
@MainActor
struct ReminderModelTests {
    let home = FakeReminderList("home", "Home")
    let store: FakeReminderStore
    let engine: TemporaryEngine
    let model: AppModel

    init() throws {
        store = FakeReminderStore(access: .notDetermined, lists: [home])
        let bridge = SystemReminderBridge(store: store)
        engine = try TemporaryEngine()
        engine.engine.setSystemReminders(store: bridge)
        let context = DateContext.test()
        let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 8)
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.reminders")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.reminders")
        model = AppModel(
            engine: engine.client, clock: SystemClock(now: now, context: context),
            defaults: defaults, reminders: RemindersConnection(bridge: bridge))
    }

    private var reminders: ReminderModel { model.reminders }

    /// Starts the app with a single reminder on January 13 and returns its view.
    private func started(_ reminder: FakeReminder) async throws -> ReminderView {
        store.access = .full
        store.add(reminder)
        await model.start()
        #expect(await model.wait { !$0.reminders.due.isEmpty })
        return try #require(reminders.due.first)
    }

    // MARK: Permission

    @Test func asksOnlyWhenThePersonConnectsAndThenShowsTheirReminders() async {
        store.add(FakeReminder("a", "Plants", in: home, day: 13))
        await model.start()
        await reminders.connection.recheck()
        #expect(reminders.connection.state == .notAsked)
        #expect(store.requests == 0)
        #expect(reminders.due.isEmpty)

        await reminders.connection.connect()
        #expect(store.requests == 1)
        #expect(reminders.connection.state == .connected)
        #expect(await model.wait { $0.reminders.due.map(\.title) == ["Plants"] })
    }

    @Test(arguments: [
        (SystemAccess.denied, RemindersConnection.State.denied), (.restricted, .restricted),
    ])
    func accessCanBeRefusedAndGivenLater(
        access: SystemAccess, state: RemindersConnection.State
    ) async {
        store.answer = access
        store.add(FakeReminder("a", "Plants", in: home, day: 13))
        await model.start()
        await reminders.connection.connect()
        #expect(reminders.connection.state == state)
        // System permission prompts are only shown once; avoid redundant requests.
        await reminders.connection.connect()
        #expect(store.requests == 1)

        store.access = .full
        await reminders.connection.recheck()
        #expect(await model.wait { $0.reminders.due.count == 1 })

        store.access = .denied
        await reminders.connection.recheck()
        #expect(await model.wait { $0.reminders.due.isEmpty })
    }

    @Test func aChangeInAnotherAppAppears() async throws {
        _ = try await started(FakeReminder("a", "Plants", in: home, day: 13))
        store.add(FakeReminder("b", "Milk", in: home, day: 14))
        #expect(await model.wait { $0.reminders.due.map(\.title) == ["Plants", "Milk"] })
    }

    /// EventKit queries over large reminder histories can block for a long time.
    @Test func aSlowSystemDoesNotHoldUpTheCalendar() async throws {
        store.access = .full
        store.fetching = .hangs
        await model.start()
        // Simulate rapid navigation queueing multiple reminder reloads.
        let loads = (0..<ProcessInfo.processInfo.activeProcessorCount * 2).map { _ in
            Task { await reminders.reload(model.visibleDays) }
        }
        try await Task.sleep(for: .milliseconds(100))
        let start = ContinuousClock.now
        _ = try await engine.client.run { try $0.calendars() }
        #expect(ContinuousClock.now - start < .seconds(5))
        // Unblock pending loads and cancel queued tasks.
        store.access = .denied
        loads.forEach { $0.cancel() }
    }

    // MARK: Checking off

    @Test func aCheckCanBeTakenBackBeforeItIsSaved() async throws {
        let item = FakeReminder("a", "Plants", in: home, day: 13)
        let shown = try await started(item)
        reminders.toggle(shown)
        #expect(reminders.isCompleted(shown))
        #expect(!item.saved.isCompleted)

        reminders.toggle(shown)
        #expect(!reminders.isCompleted(shown))
        // The pending save must be canceled when unchecked.
        await reminders.flush()
        #expect(!item.saved.isCompleted)
    }

    @Test func quittingSavesACheckThatWasJustMade() async throws {
        let item = FakeReminder("a", "Plants", in: home, day: 13)
        let shown = try await started(item)
        reminders.toggle(shown)
        #expect(reminders.hasUnsavedTicks)
        await reminders.flush()
        #expect(item.saved.isCompleted)
        #expect(!reminders.hasUnsavedTicks)
        // Completed reminders are hidden by default.
        #expect(await model.wait { $0.reminders.due.isEmpty })
    }

    @Test func aCheckIsSavedByItselfAfterAMoment() async throws {
        let item = FakeReminder("a", "Plants", in: home, day: 13)
        let shown = try await started(item)
        let quick = ReminderModel(
            engine: engine.client, connection: reminders.connection, patience: .milliseconds(20))
        quick.toggle(shown)
        #expect(await model.wait { _ in item.saved.isCompleted })
    }

    @Test func aCheckThatCannotBeSavedGoesAwayAndSaysSo() async throws {
        let shown = try await started(FakeReminder("a", "Plants", in: home, day: 13))
        store.failure = CocoaError(.fileWriteUnknown)
        reminders.toggle(shown)
        await reminders.flush()
        #expect(!reminders.isCompleted(shown))
        #expect(model.notice != nil)
    }

    @Test func aReadOnlyListCannotBeCheckedOff() async throws {
        home.allowsChanges = false
        let shown = try await started(FakeReminder("a", "Plants", in: home, day: 13))
        reminders.toggle(shown)
        #expect(!reminders.isCompleted(shown))
    }

    // MARK: Editing

    @Test func editingSavesTheChangeAndClosesTheEditor() async throws {
        let item = FakeReminder("a", "Plants", in: home, day: 13)
        item.fields.text = "Use rainwater"
        let shown = try await started(item)
        await reminders.edit(shown, at: model.clock)
        let form = try #require(reminders.form)
        form.setMinute(17 * 60)
        await reminders.save()
        #expect(reminders.form == nil)
        #expect(item.saved.due?.hour == 17)
        #expect(item.saved.text == "Use rainwater")
        // Timed reminders must carry a due-time alarm so system notifications fire.
        let five = model.clock.context.date(on: Day(year: 2027, month: 1, day: 13), hour: 17)
        #expect(item.saved.alarms.map(\.absoluteDate) == [five])
    }

    @Test func aNewReminderGoesToTheDefaultList() async throws {
        let work = FakeReminderList("work", "Work")
        store.listList.append(work)
        store.defaultListID = "work"
        _ = try await started(FakeReminder("a", "Plants", in: home, day: 13))
        let day = Day(year: 2027, month: 1, day: 15)
        await reminders.create(due: ReminderDueView(day: day, minute: nil), at: model.clock)
        try #require(reminders.form).title = "Book train"
        await reminders.save()
        let made = try #require(store.items.first { $0.name == "Book train" })
        #expect(made.home?.id == "work")
        #expect(made.saved.due?.day == 15)
        #expect(made.saved.due?.hour == nil)
        #expect(made.saved.alarms.isEmpty)
    }

    @Test func cancelingAsksBeforeItDiscardsChanges() async throws {
        let shown = try await started(FakeReminder("a", "Plants", in: home, day: 13))
        await reminders.edit(shown, at: model.clock)
        reminders.cancelEditing()
        #expect(reminders.form == nil)

        await reminders.edit(shown, at: model.clock)
        reminders.form?.title = "Water plants"
        reminders.cancelEditing()
        #expect(reminders.form != nil)
        #expect(reminders.asksToDiscard)
    }

    // MARK: In the calendar

    @Test func selectingAnEventLetsGoOfTheReminder() async throws {
        let entry = try #require(
            ReminderEntry(due: try await started(FakeReminder("a", "Plants", in: home, day: 13))))
        model.select(entry)
        #expect(model.selectedReminder == entry)
        #expect(model.selectedDay == entry.day)
        model.selectedOccurrenceID = "event"
        #expect(model.selectedReminder == nil)

        // Clearing `selectedOccurrenceID` (e.g., via Escape or month navigation) also clears reminder selection.
        model.select(entry)
        model.selectedOccurrenceID = nil
        #expect(model.selectedReminder == nil)
    }

    @Test func tabStepsThroughEventsAndRemindersInOrderOfTime() async throws {
        let day = Day(year: 2027, month: 1, day: 13)
        let context = model.clock.context
        store.access = .full
        store.add(FakeReminder("a", "Call", in: home, day: 13, hour: 10))
        await model.start()
        await model.perform(.createEvent) { engine in
            for (title, hour) in [("Early", 9), ("Late", 11)] {
                let start = context.date(on: day, hour: hour).ms
                var draft = try engine.draftForNewEvent(
                    startMs: start, endMs: start + 3_600_000, allDay: false)
                draft.title = title
                _ = try engine.saveEvent(draft: draft, scope: .allEvents)
            }
        }
        #expect(await model.wait { $0.occurrences.count == 2 && $0.reminders.due.count == 1 })
        var titles: [String?] = []
        model.selectedDay = day
        while model.selectNextOccurrence(backward: false) {
            titles.append(model.selectedOccurrence?.title ?? model.selectedReminder?.reminder.title)
        }
        #expect(titles == ["Early", "Call", "Late"])
    }
}
