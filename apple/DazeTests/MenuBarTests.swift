#if os(macOS)
    import AppKit
    import DazeFFI
    import SwiftUI
    import Testing

    @testable import Daze

    private nonisolated let context = DateContext.test()
    private nonisolated let day = Day(year: 2027, month: 1, day: 13)

    private nonisolated func at(
        _ hour: Int, _ minute: Int = 0, _ second: Int = 0, day offset: Int = 0
    )
        -> Int64
    {
        context.date(on: day + offset, hour: hour, minute: minute).ms + Int64(second) * 1000
    }

    private nonisolated func event(
        _ title: String, _ start: Int64, minutes: Int64 = 60, status: EventStatusView = .confirmed,
        isFree: Bool = false, rsvp: RsvpView? = nil, allDay: AllDayDates? = nil,
        hasCall: Bool = false
    ) -> OccurrenceView {
        OccurrenceView(
            id: title, eventId: title, seriesId: nil, key: title, calendarId: "work", title: title,
            location: nil, color: "#1A73E8", startMs: start, endMs: start + minutes * minute,
            allDay: allDay, isRecurring: false, isOverride: false, status: status, isFree: isFree,
            rsvp: rsvp, hasGuests: false, hasConference: hasCall, hasNotes: false, isBirthday: false, canEdit: true)
    }

    struct MenuBarNextEventTests {
        private func title(
            at now: Int64, _ events: [OccurrenceView], lead: MenuBarOptions.Lead = .halfHour
        ) -> String? {
            MenuBarNextEvent.event(in: events, nowMs: now, lead: lead, context: context)?.title
        }

        @Test func theNextEventTakesOverShortlyBeforeItStarts() {
            let events = [event("First", at(10)), event("Second", at(11)), event("Third", at(15))]
            #expect(title(at: at(9, 29), events) == nil)
            #expect(title(at: at(9, 30), events) == "First")
            #expect(title(at: at(10, 45), events) == "First")
            #expect(title(at: at(10, 50), events) == "Second")
            #expect(title(at: at(11, 59), events) == "Second")
            #expect(title(at: at(12), events) == nil)
            // When multiple events are in progress, select the one that started most recently.
            #expect(title(at: at(10, 30), [event("Long", at(8), minutes: 300)] + events) == "First")
        }

        @Test func skipsEventsThatDoNotTakeUpTime() {
            let dates = AllDayDates(start: day.localDate, end: (day + 1).localDate)
            let events = [
                event("All day", at(0), minutes: 1440, allDay: dates),
                event("Declined", at(10), rsvp: .declined, hasCall: true),
                event("Canceled", at(10), status: .cancelled, hasCall: true),
                event("Free", at(10), isFree: true, hasCall: true),
                event("Invited", at(10, 5), rsvp: .needsAction, hasCall: true),
            ]
            #expect(title(at: at(10), events) == "Invited")
            #expect(MenuBarNextEvent.calls(in: events, nowMs: at(10)).map(\.title) == ["Invited"])
            #expect(title(at: at(10), Array(events.dropLast())) == nil)
        }

        @Test func leadsReachPastMidnightUnlessTheyMeanToday() {
            let events = [event("Red-eye", at(0, 30, day: 1))]
            #expect(title(at: at(22), events, lead: .threeHours) == "Red-eye")
            #expect(title(at: at(22), events, lead: .today) == nil)
            #expect(title(at: at(8), [event("Dinner", at(20))], lead: .today) == "Dinner")
        }

        @Test func wordsTheTimeLeft() {
            var options = MenuBarOptions()
            let review = event("Roadmap review", at(11))
            func text(_ now: Int64) -> String {
                MenuBarNextEvent.text(for: review, nowMs: now, options: options, locale: .us)
            }
            #expect(text(at(10, 48)) == "Roadmap review in 12 min")
            #expect(text(at(10, 48, 1)) == "Roadmap review in 12 min")
            #expect(text(at(10, 59, 59)) == "Roadmap review in 1 min")
            #expect(text(at(9, 55)) == "Roadmap review in 1 hr, 5 min")
            #expect(text(at(11)) == "Roadmap review now")
            options.titleLimit = 10
            #expect(text(at(11)) == "Roadmap r… now")
            options.hidesTitles = true
            #expect(text(at(10, 48)) == "in 12 min")
        }

        @Test func shortensTitles() {
            func short(_ title: String) -> String { MenuBarNextEvent.shortened(title, to: 10) }
            #expect(short("Ten chars!") == "Ten chars!")
            #expect(short("Eleven char") == "Eleven ch…")
            // No space before the ellipsis, and no line breaks.
            #expect(short("Planning the launch") == "Planning…")
            #expect(short("One\n two") == "One two")
            #expect(
                short(String(repeating: "👩‍👩‍👧", count: 11)) == String(repeating: "👩‍👩‍👧", count: 9) + "…")
        }

        /// The menu bar item sleeps until `nextChange`, so the rendered label must remain constant
        /// between wakes.
        @Test(arguments: MenuBarOptions.Lead.allCases)
        func nothingChangesBetweenWakes(lead: MenuBarOptions.Lead) {
            var options = MenuBarOptions()
            options.showsNextEvent = true
            options.lead = lead
            let events = [
                event("Long", at(9), minutes: 240),
                event("Odd", at(9, 40, 20), minutes: 25, hasCall: true),
                event("Next", at(10)), event("Call", at(12, 30), hasCall: true),
            ]
            func label(_ now: Int64) -> MenuBarLabel {
                MenuBarLabel(
                    options: options, occurrences: events,
                    hasCall: !MenuBarNextEvent.calls(in: events, nowMs: now).isEmpty, nowMs: now,
                    today: day, context: context)
            }
            var now = at(5)
            var wakes = 0
            while let next = MenuBarNextEvent.nextChange(
                in: events, nowMs: now, options: options, context: context)
            {
                #expect(next > now)
                let current = label(now)
                for moment in stride(from: now, to: next, by: 5000) {
                    #expect(label(moment) == current, "\(moment - at(0)) ms into the day")
                }
                (now, wakes) = (next, wakes + 1)
            }
            // The last event has ended.
            #expect(now == at(13, 30))
            // Wakes at most roughly once per minute.
            #expect(wakes < 9 * 60)
        }

        @Test func sleepsWhenThereIsNothingToShow() {
            let events = [event("Review", at(11)), event("Call", at(14), hasCall: true)]
            var options = MenuBarOptions()
            func next(_ now: Int64) -> Int64? {
                MenuBarNextEvent.nextChange(
                    in: events, nowMs: now, options: options, context: context)
            }
            // When the next-event display is off, only call-window transitions trigger wakes.
            #expect(next(at(9)) == at(13, 50))
            #expect(next(at(15)) == nil)
            options.showsNextEvent = true
            #expect(next(at(9)) == at(10, 30))
            #expect(next(at(10, 30)) == at(10, 31))
        }
    }

    struct MenuBarLabelTests {
        private func label(_ change: (inout MenuBarOptions) -> Void) -> MenuBarLabel {
            var options = MenuBarOptions()
            change(&options)
            return MenuBarLabel(
                options: options, occurrences: [event("Roadmap review with everyone", at(11))],
                hasCall: true, nowMs: at(10, 48), today: day, context: context)
        }

        @Test func showsAndReadsWhatIsChosen() {
            let usual = label { _ in }
            #expect(usual.showsIcon && usual.showsCall)
            #expect(usual.day == "13")
            #expect(usual.event == nil)
            #expect(usual.spoken == "Daze, Wednesday, January 13, Call ready to join")

            let icon = label { ($0.look, $0.showsCallIcon) = (.icon, false) }
            #expect(icon.day == nil && !icon.showsCall)
            #expect(icon.spoken == "Daze")

            let date = label {
                ($0.look, $0.showsNextEvent, $0.showsCallIcon) = (.date, true, false)
            }
            #expect(date.day == "Wed 13" && !date.showsIcon)
            #expect(date.event == "Roadmap review with… in 12 min")
            #expect(
                date.spoken
                    == "Daze, Wednesday, January 13, Roadmap review with everyone in 12 minutes")
        }

        @Test func hiddenTitlesAreNotReadEither() {
            let hidden = label { ($0.showsNextEvent, $0.hidesTitles) = (true, true) }
            #expect(hidden.event == "in 12 min")
            #expect(!hidden.spoken.contains("Roadmap"))
            #expect(hidden.spoken.contains("in 12 minutes"))
        }
    }

    @MainActor
    struct MenuBarStatusTests {
        /// A started model over sample data at the given time on January 13, 2027.
        private func model(at hour: Int, _ minute: Int) async -> AppModel {
            let now = context.date(on: day, hour: hour, minute: minute)
            let engine = SampleEngine(today: now, context: context)
            let model = AppModel(
                engine: EngineClient { engine }, clock: SystemClock(now: now, context: context),
                defaults: emptyDefaults("status"))
            await model.start()
            return model
        }

        @Test func loadsTheCallThatCanBeJoined() async {
            let early = await model(at: 9, 19)
            let status = MenuBarStatus()
            await status.load(early)
            await status.update(early)
            #expect(status.occurrences?.contains { $0.title == "Team standup" } == true)
            #expect(status.call == nil)

            let model = await model(at: 9, 20)
            await status.update(model)
            #expect(status.call?.occurrence.title == "Team standup")
            #expect(status.call?.conference.url == "https://meet.example.com/standup")
        }

        @Test func leavesOutHiddenCalendarsButNotNewOnes() async throws {
            let model = await model(at: 9, 25)
            model.menuBar.options.hiddenCalendars = ["work"]
            let status = MenuBarStatus()
            await status.load(model)
            await status.update(model)
            #expect(status.occurrences?.isEmpty == false)
            #expect(status.occurrences?.contains { $0.calendarId == "work" } == false)
            #expect(status.call == nil)

            let start = at(16)
            let added = try await model.engine.run { engine in
                let calendar = try engine.createLocalCalendar(name: "Choir", color: "#33B679")
                var draft = try engine.draftForNewEvent(
                    startMs: start, endMs: start + hour, allDay: false)
                (draft.calendarId, draft.title) = (calendar.id, "Rehearsal")
                _ = try engine.saveEvent(draft: draft, scope: .allEvents)
                return calendar.id
            }
            await status.load(model)
            #expect(status.occurrences?.contains { $0.calendarId == added } == true)
        }

        @Test func listsRemindersThatAreOverdueOrDueToday() async throws {
            let now = context.date(on: day, hour: 9)
            let engine = SampleEngine(today: now, context: context, withReminders: true)
            let model = await AppModel.started(engine: engine)
            func ids() -> [String] { MenuBarAgenda.reminders(in: model).map(\.reminder.id) }
            let all = ["expenses", "passport", "milk", "plants", "vitamins", "slides", "call", "invite"]
            #expect(await model.wait { _ in Set(ids()) == Set(all) })
            #expect(ids().prefix(2) == ["expenses", "passport"])

            // Completion is delayed briefly to allow undoing accidental clicks.
            let first = try #require(MenuBarAgenda.reminders(in: model).first?.reminder)
            model.reminders.toggle(first)
            #expect(ids().first == "expenses")
            await model.reminders.flush()
            #expect(await model.wait { _ in ids().first == "passport" })

            // Reminders completed earlier today are excluded from the popover even when showing completed reminders is enabled.
            try await model.engine.run { try $0.setShowsCompletedReminders(shows: true) }
            #expect(await model.wait { $0.reminders.overview.today.contains { $0.isCompleted } })
            #expect(!ids().contains("package"))

            model.menuBar.options.showsReminders = false
            #expect(ids().isEmpty)
        }

        @Test func doesNothingWhileTheItemIsOff() async {
            let model = await model(at: 9, 25)
            model.menuBar.options.isShown = false
            let status = MenuBarStatus()
            await status.follow(model)
            #expect(status.occurrences == nil)
            #expect(status.call == nil)
        }
    }

    @MainActor
    struct MenuBarSettingsTests {
        @Test func optionsSurviveARelaunch() {
            let defaults = emptyDefaults("settings")
            #expect(MenuBarSettings(defaults: defaults).options == MenuBarOptions())

            let changed = MenuBarOptions(
                isShown: false, look: .date, showsNextEvent: true, lead: .today, titleLimit: 40,
                hidesTitles: true, showsCallIcon: false, days: 7, hiddenCalendars: ["work", "home"],
                showsReminders: false)
            MenuBarSettings(defaults: defaults).options = changed
            #expect(MenuBarSettings(defaults: defaults).options == changed)
        }

        @Test func ignoresValuesItDoesNotKnow() {
            let defaults = emptyDefaults("settings")
            defaults.set("sundial", forKey: "MenuBarLook")
            defaults.set(5000, forKey: "MenuBarTitleLimit")
            defaults.set(-1, forKey: "MenuBarDays")
            #expect(MenuBarSettings(defaults: defaults).options == MenuBarOptions())
        }
    }

    @MainActor
    struct MainWindowOpenerTests {
        /// The test host runs with neither a window nor a menu bar item, matching a login launch
        /// with the menu bar disabled.
        @Test func theWindowCanOpenWithoutAMenuBarItem() throws {
            #expect(MainWindowOpener.window?.isVisible != true)
            #expect(try #require(AppDelegate.current).mainWindow.canOpen)
        }

        @Test func aRequestMadeTooEarlyIsKept() {
            let opener = MainWindowOpener()
            var openings = 0
            opener.open()
            #expect(opener.isRequested && !opener.canOpen)
            opener.adopt { openings += 1 }
            #expect(openings == 1)
            // Re-registering the opener must not re-open the window.
            opener.adopt { openings += 1 }
            #expect(openings == 1)
            opener.open()
            #expect(openings == 2)
        }
    }

    @MainActor private func emptyDefaults(_ name: String) -> UserDefaults {
        let suite = "dev.abdeen.calendar.tests.menubar.\(name)"
        let defaults = UserDefaults(suiteName: suite)!
        defaults.removePersistentDomain(forName: suite)
        return defaults
    }
#endif
