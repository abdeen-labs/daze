import DazeFFI
import Foundation
import Testing
import UserNotifications

@testable import Daze

nonisolated private let token = Data([1, 2, 3])
nonisolated private let push = PushPayload(json: Data("{}".utf8))

nonisolated extension PushedAlertView {
    fileprivate static func test(
        _ id: String = "a", title: String = "Standup", location: String? = nil,
        time: PushedAlertTime, call: ConferenceView? = nil
    ) -> PushedAlertView {
        PushedAlertView(
            id: id, fireAtMs: 0, title: title, location: location, time: time, isSnooze: false,
            call: call)
    }
}

/// Tests for iPhone push-alert handling against `SyncBench`.
@MainActor @Suite(.serialized) struct PushedAlertTests {
    // MARK: Push token registration

    @Test func theServerGetsTheTokenOnceThereIsAnAccount() async throws {
        let bench = await SyncBench.withoutAccount()
        await bench.pushes.received(token: token)
        #expect(!bench.engine.syncCalls.contains(.setPushToken(token, .development)))
        try await bench.sync.recoverAccount(recoveryKey: "key", name: "Phone")
        #expect(await tokens(1, in: bench))
        // Returning to the foreground or syncing does not re-upload an unchanged token.
        await bench.model.becameActive()
        await bench.pushes.update()
        #expect(tokenCount(bench) == 1)
        // Signing out clears server-side device state, so rejoining must re-register the token.
        try await bench.sync.signOut()
        #expect(await bench.wait { bench.sync.state.phase == .noAccount })
        await bench.pushes.update()
        try await bench.sync.recoverAccount(recoveryKey: "key", name: "Phone")
        #expect(await tokens(2, in: bench))
        #expect(bench.pushCenter.requests == 0, "Joining requested notification permission automatically")
    }

    @Test func turningNotificationsOffAndOnReachesTheServer() async throws {
        let bench = await SyncBench()
        bench.pushCenter.status = .allowed
        await bench.pushes.received(token: token)
        #expect(tokenCount(bench) == 1)
        bench.pushCenter.status = .denied
        await bench.model.becameActive()
        await bench.model.becameActive()
        #expect(bench.engine.syncCalls.count { $0 == .removePushToken } == 1)
        bench.pushCenter.status = .allowed
        await bench.model.becameActive()
        #expect(tokenCount(bench) == 2)
    }

    @Test func aTokenThatDidNotGetThroughIsSentAgainAfterTheNextSync() async throws {
        let bench = await SyncBench()
        // Complete initial state check so only the subsequent sync triggers a retry.
        await bench.pushes.update()
        bench.engine.change { $0.sync.nextFailure = .Offline }
        await bench.pushes.received(token: token)
        #expect(tokenCount(bench) == 1)
        await bench.sync.syncNow()
        #expect(await tokens(2, in: bench))
    }

    private func tokenCount(_ bench: SyncBench) -> Int {
        bench.engine.syncCalls.count { $0 == .setPushToken(token, .development) }
    }

    private func tokens(_ count: Int, in bench: SyncBench) async -> Bool {
        await bench.wait { tokenCount(bench) == count }
    }

    // MARK: Pushes

    @Test func whatWasDismissedElsewhereLosesItsNotifications() async {
        let bench = await SyncBench { $0.pushes = [.dismissed(alertIds: ["a", "b"])] }
        #expect(await bench.pushes.received(push))
        #expect(bench.pushCenter.withdrawn == ["a", "b"])
    }

    @Test func anAlertThatWasDealtWithIsNotShownOverTheApp() async {
        let alert = PushedAlertView.test(time: .timed(startMs: 0, endMs: 1))
        let bench = await SyncBench {
            $0.pushes = [
                .alert(alert: alert, alreadyHandled: true),
                .alert(alert: alert, alreadyHandled: false),
            ]
        }
        #expect(await !bench.pushes.shouldShow(push))
        #expect(await bench.pushes.shouldShow(push))
        // Undecryptable payloads still display the fallback notification.
        #expect(await bench.pushes.shouldShow(push))
    }

    // MARK: Notification actions

    /// An event at 10:00, an hour from now, whose alert was pushed.
    private func benchWithEvent(isHere: Bool = true) async throws -> (SyncBench, AlertedEventView) {
        let bench = await SyncBench()
        let start = bench.now.addingTimeInterval(3600)
        var draft = try bench.engine.draftForNewEvent(
            startMs: start.ms, endMs: start.ms + hour, allDay: false)
        draft.title = "Standup"
        let id = try bench.engine.saveEvent(draft: draft, scope: .allEvents)
        let occurrence = try #require(
            try bench.engine.occurrences(startMs: start.ms, endMs: start.ms + hour)
                .first { $0.eventId == id })
        let event = AlertedEventView(eventId: id, key: occurrence.key)
        bench.engine.updateSync {
            if isHere { $0.alertedEvents["a"] = event }
            $0.pushes = [
                .alert(
                    alert: .test(time: .timed(startMs: start.ms, endMs: start.ms + hour)),
                    alreadyHandled: false)
            ]
        }
        return (bench, event)
    }

    /// iOS may suspend the app immediately after handling a notification response, so dismissal
    /// must sync immediately.
    @Test func dismissingIsStoredAndThenSynced() async throws {
        let (bench, _) = try await benchWithEvent()
        let before = bench.engine.syncCalls.count
        await bench.pushes.respond(.dismiss, to: push)
        #expect(bench.engine.read { $0.finishedAlerts.contains("a") })
        #expect(
            Array(bench.engine.syncCalls.dropFirst(before)) == [.handlePush(push.json), .syncNow])
    }

    @Test(arguments: [
        (AlertResponse.snooze(minutes: 15), 15 * minute), (.snoozeUntilStart, 60 * minute),
    ])
    func snoozingBringsTheAlertBackLater(response: AlertResponse, after: Int64) async throws {
        let (bench, event) = try await benchWithEvent()
        await bench.pushes.respond(response, to: push)
        let snooze = try #require(bench.engine.read { $0.snoozes }.first)
        #expect(snooze.eventId == event.eventId)
        #expect(snooze.fireAtMs == bench.now.ms + after)
        #expect(bench.engine.syncCalls.last == .syncNow)
    }

    @Test func joiningOpensTheCallAsItIsNow() async throws {
        let (bench, event) = try await benchWithEvent()
        var joined: [String] = []
        bench.model.openCall = { joined.append($0.url) }
        // When the event no longer has a call link, open the event instead of the stale link.
        bench.engine.updateSync { $0.pushes = [Self.withCall, Self.withCall, Self.withCall] }
        await bench.pushes.respond(.join, to: push)
        #expect(joined.isEmpty)
        #expect(bench.pushes.opening?.alert.id == "a")

        let call = ConferenceView.test("https://meet.google.com/abc-defg-hij")
        bench.engine.change { sample in
            let index = sample.events.firstIndex { $0.id == event.eventId }!
            sample.events[index].conference = call
        }
        await bench.pushes.respond(.join, to: push)
        #expect(joined == [call.url])
        #expect(bench.engine.read { $0.finishedAlerts.contains("a") })
        #expect(bench.engine.syncCalls.last == .syncNow)

        // Fall back to the alert's embedded link when the event has not synced locally yet.
        bench.engine.updateSync { $0.alertedEvents = [:] }
        await bench.pushes.respond(.join, to: push)
        #expect(joined == [call.url, ConferenceView.test().url])
    }

    private static let withCall = PushResultView.alert(
        alert: .test(time: .timed(startMs: 0, endMs: 1), call: .test()), alreadyHandled: false)

    @Test func snoozingAnEventThatIsNotHereSaysSo() async throws {
        let (bench, _) = try await benchWithEvent(isHere: false)
        await bench.pushes.respond(.snooze(minutes: 5), to: push)
        #expect(bench.model.notice != nil)
        #expect(bench.engine.read { $0.snoozes }.isEmpty)
    }

    @Test func tappingOpensTheEventOnceItIsHere() async throws {
        let (bench, event) = try await benchWithEvent(isHere: false)
        let phone = phone(bench)
        await bench.pushes.respond(.open, to: push)
        let opening = try #require(bench.pushes.opening)
        bench.pushes.opened(opening)
        #expect(bench.pushes.opening == nil)
        phone.go(to: phone.position.day + 40)
        phone.show(opening.alert)
        #expect(phone.position.day == bench.model.clock.context.day(atMs: bench.now.ms))
        try await Task.sleep(for: .milliseconds(150))
        #expect(phone.openEvent == nil)
        bench.engine.updateSync { $0.alertedEvents["a"] = event }
        #expect(await bench.wait { phone.openEvent?.eventId == event.eventId })
    }

    @Test func goingSomewhereElseCallsOffTheSearch() async throws {
        let (bench, event) = try await benchWithEvent(isHere: false)
        let phone = phone(bench)
        await bench.pushes.respond(.open, to: push)
        let alert = try #require(bench.pushes.opening?.alert)
        phone.show(alert)
        let day = phone.position.day
        phone.go(to: day + 1)
        phone.go(to: day)
        bench.engine.updateSync { $0.alertedEvents["a"] = event }
        try await Task.sleep(for: .milliseconds(400))
        #expect(phone.openEvent == nil)
    }

    private func phone(_ bench: SyncBench) -> PhoneCalendar {
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests.pushes")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests.pushes")
        let phone = PhoneCalendar(model: bench.model, defaults: defaults)
        phone.start()
        return phone
    }
}

/// Tests for `PushedAlertContent` notification extension logic.
@MainActor struct PushedAlertContentTests {
    private let context = DateContext.test()
    private var now: Date { context.date(on: Day(year: 2027, month: 1, day: 13), hour: 9) }

    private func filled(_ alert: PushedAlertView) -> UNNotificationContent {
        let content = UNMutableNotificationContent()
        content.title = "Upcoming event"
        content.categoryIdentifier = AlertCategory.pushed
        PushedAlertContent.fill(content, with: alert, nowMs: now.ms, in: context)
        return content
    }

    @Test func onlyAnEventThatHasNotStartedCanBeSnoozedUntilItDoes() {
        func category(startingIn ms: Int64) -> String {
            filled(.test(time: .timed(startMs: now.ms + ms, endMs: now.ms + ms + hour)))
                .categoryIdentifier
        }
        #expect(category(startingIn: 10 * minute) == AlertCategory.upcoming)
        #expect(category(startingIn: 0) == AlertCategory.started)
        let tomorrow = Day(year: 2027, month: 1, day: 14).localDate
        let allDay = PushedAlertTime.allDay(
            dates: AllDayDates(start: tomorrow, end: tomorrow))
        #expect(filled(.test(time: allDay)).categoryIdentifier == AlertCategory.started)
    }

    @Test func theSnoozesAreTogetherFromShortestToLongestWithDismissLast() {
        let snoozes: [AlertResponse] = [.snooze(minutes: 5), .snooze(minutes: 15), .snooze(minutes: 60)]
        let expected: [String: [AlertResponse]] = [
            AlertCategory.upcoming: snoozes + [.snoozeUntilStart, .dismiss],
            AlertCategory.started: snoozes + [.dismiss],
            AlertCategory.pushed: snoozes + [.dismiss],
            AlertCategory.upcomingCall: [.join] + snoozes + [.snoozeUntilStart, .dismiss],
            AlertCategory.startedCall: [.join] + snoozes + [.dismiss],
        ]
        let offered = AlertCategory.all.map { category in
            (category.identifier, category.actions.compactMap { AlertResponse(actionID: $0.identifier) })
        }
        #expect(Dictionary(uniqueKeysWithValues: offered) == expected)
    }

    @Test func onlyAnAlertWithACallOffersToJoin() throws {
        let soon = PushedAlertTime.timed(startMs: now.ms + minute, endMs: now.ms + hour)
        let past = PushedAlertTime.timed(startMs: now.ms - minute, endMs: now.ms + hour)
        func actions(_ alert: PushedAlertView) throws -> [AlertResponse?] {
            let id = filled(alert).categoryIdentifier
            let category = try #require(AlertCategory.all.first { $0.identifier == id })
            return category.actions.map { AlertResponse(actionID: $0.identifier) }
        }
        for time in [soon, past] {
            #expect(try actions(.test(time: time, call: .test())).first == .join)
            #expect(try !actions(.test(time: time)).contains(.join))
        }
    }

    /// Notification copy matches macOS `AlertNotice` for the same event.
    @Test func readsLikeAnAlertOnTheMac() {
        let start = now.ms + 10 * minute
        let content = filled(
            .test(title: "", location: "Pine Street", time: .timed(startMs: start, endMs: start)))
        let mac = AlertNotice(
            .test("a", fireAt: 0, start: start, title: "", location: "Pine Street"),
            nowMs: now.ms, in: context)
        #expect(content.title == mac.title)
        #expect(content.body == mac.body)
    }

    @Test func whatCannotBeOpenedIsLeftAlone() {
        let content = UNMutableNotificationContent()
        content.userInfo = ["daze": ["kind": "alert", "sealed": "nonsense"]]
        #expect(PushedAlertContent.opened(content, secrets: MemorySecrets()) == nil)
        // Non-JSON-serializable `userInfo` values must not crash the extension.
        content.userInfo = ["date": Date.now]
        #expect(PushedAlertContent.opened(content, secrets: MemorySecrets()) == nil)
    }

    @Test func theExtensionReachesNoOtherSecret() throws {
        let all = MemorySecrets()
        try all.set(key: "sync-alert-keys", value: Data([1]))
        try all.set(key: "sync-account", value: Data([2]))
        let secrets = AlertKeySecrets(keychain: all)
        #expect(try secrets.get(key: "sync-alert-keys") == Data([1]))
        #expect(throws: SecretError.self) { try secrets.get(key: "sync-account") }
        #expect(throws: SecretError.self) { try secrets.delete(key: "sync-alert-keys") }
        #expect(throws: SecretError.self) {
            try secrets.set(key: "sync-alert-keys", value: Data())
        }
        #expect(try all.get(key: "sync-alert-keys") == Data([1]))
    }
}
