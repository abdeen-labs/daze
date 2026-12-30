import DazeFFI
import Foundation
import Testing

@testable import Daze

struct AccountStateTests {
    private func status(
        _ id: String, synced: Int64?, error: String? = nil, isHidden: Bool = false
    ) -> SyncStatusView {
        SyncStatusView(
            calendarId: id, accountId: "a", role: .owner, isPrimary: false, isHidden: isHidden,
            lastSyncedMs: synced, lastError: error, unsentChanges: 0)
    }

    @Test func saysTheMostPressingThing() {
        var account = AccountView.sample(id: "a", name: nil)
        account.lastError = "Google is busy."
        account.needsSignIn = true
        let failed = [status("1", synced: 1, error: "No."), status("2", synced: 5)]
        #expect(AccountState(account, statuses: failed, isSyncing: true) == .needsSignIn)
        account.needsSignIn = false
        #expect(AccountState(account, statuses: failed, isSyncing: true) == .syncing)
        #expect(
            AccountState(account, statuses: failed, isSyncing: false) == .failing("Google is busy."))
        account.lastError = nil
        #expect(AccountState(account, statuses: failed, isSyncing: false) == .someFailing(1))
    }

    @Test func isOnlyAsFreshAsItsOldestCalendar() {
        let account = AccountView.sample(id: "a", name: nil)
        // One that is off the list on Google isn't synced, so it doesn't count.
        let statuses = [
            status("1", synced: 9_000), status("2", synced: 4_000),
            status("3", synced: 1, error: "Old.", isHidden: true),
        ]
        #expect(
            AccountState(account, statuses: statuses, isSyncing: false)
                == .upToDate(Date(timeIntervalSince1970: 4)))
        #expect(AccountState(account, statuses: [], isSyncing: false) == .notSyncedYet)
    }
}

@MainActor
struct GoogleAccountTests {
    @Test func anOwnersCalendarCanBeDeletedAndSomeoneElsesOnlyLeft() async {
        let bench = await GoogleBench()
        let own = bench.google.rights(to: bench.calendar("g-launch"))
        #expect(own.removal == .delete)
        #expect(own.sharing == .allowed)
        let shared = bench.google.rights(to: bench.calendar("g-team"))
        #expect(shared.removal == .unsubscribe)
        #expect(shared.canRename)
        #expect(shared.sharing == .unavailable)
        #expect(bench.google.rights(to: bench.calendar("g-alex")).removal == nil)
    }

    @Test func withheldPermissionsTakeAwayWhatNeedsThem() async {
        let bench = await GoogleBench()
        bench.engine.updateGoogle {
            $0.accounts[0].canManageCalendars = false
            $0.accounts[0].canShare = false
        }
        await bench.google.reload()
        let own = bench.google.rights(to: bench.calendar("g-launch"))
        #expect(!own.canRename)
        #expect(own.removal == nil)
        #expect(own.canRecolor)
        #expect(own.sharing == .needsPermission)
        // Renaming or unsubscribing from a shared calendar only affects the user's own list.
        let shared = bench.google.rights(to: bench.calendar("g-team"))
        #expect(shared.canRename)
        #expect(shared.removal == .unsubscribe)
    }

    @Test func theSidebarGroupsByAccountAndLeavesOutCalendarsHiddenOnGoogle() async {
        let bench = await GoogleBench()
        func groups() -> [CalendarGroup] {
            CalendarGroup.sidebar(calendars: bench.model.calendars, google: bench.google)
                .filter { $0.accountID != nil }
        }
        #expect(groups().map(\.accountID) == ["studio", "home-google"])
        #expect(groups()[0].calendars.map(\.id) == ["g-alex", "g-launch", "g-team", "g-rooms"])

        // An account whose calendars couldn't be listed still shows, with its marker.
        bench.engine.updateGoogle {
            $0.accounts.append(.sample(id: "new", name: "new@example.com"))
        }
        await bench.google.reload()
        #expect(groups().map(\.title).contains("new@example.com"))
    }

    @Test func syncNowCoversEveryListedCalendarAndClearsTheirErrors() async {
        let bench = await GoogleBench()
        let account = bench.google.account(id: "studio")!
        #expect(bench.google.state(of: account) == .someFailing(1))
        let calls = await bench.calls { await bench.google.sync(accountID: "studio") }
        #expect(calls.contains(.refreshAccount("studio")))
        #expect(calls.contains(.refreshCalendar("g-rooms")))
        #expect(!calls.contains(.refreshCalendar("g-archive")))
        guard case .upToDate = bench.google.state(of: bench.google.account(id: "studio")!) else {
            Issue.record("Not up to date")
            return
        }
    }

    @Test func signingOutTakesTheAccountAndItsCalendarsAway() async {
        let bench = await GoogleBench()
        await bench.commands.performAsync(.signOut) {
            try await $0.signOut(accountId: "studio", everywhere: true)
        }
        #expect(
            await bench.model.wait { model in
                model.google.accounts.map(\.id) == ["home-google"]
                    && !model.calendars.contains { $0.id.hasPrefix("g-launch") }
            })
        #expect(bench.google.problems.isEmpty)
    }
}
