#if os(macOS)
    import Foundation
    import Testing

    @testable import Daze

    /// The system's list of login items, pretended. Nothing here touches the real one.
    private actor FakeLoginItems: LoginItemService {
        struct Refused: Error {}

        var current: LoginItemStatus
        /// What registering leads to. Nil means it fails and changes nothing.
        let registered: LoginItemStatus?
        let canUnregister: Bool
        private(set) var registrations = 0

        init(
            _ current: LoginItemStatus = .off, registered: LoginItemStatus? = .on,
            canUnregister: Bool = true
        ) {
            self.current = current
            self.registered = registered
            self.canUnregister = canUnregister
        }

        func status() -> LoginItemStatus { current }

        func register() throws {
            registrations += 1
            guard let registered else { throw Refused() }
            current = registered
            // macOS both throws and records the request when approval is needed.
            if registered == .requiresApproval { throw Refused() }
        }

        func unregister() throws {
            guard canUnregister else { throw Refused() }
            current = .off
        }

        func set(_ status: LoginItemStatus) { current = status }
        @MainActor func openSystemSettings() {}
    }

    @MainActor
    struct LoginItemTests {
        @Test func showsAndChangesTheStatus() async {
            let model = LoginItemModel(service: FakeLoginItems())
            #expect(model.status == nil)
            await model.refresh()
            #expect(!model.isRequested)
            await model.set(true)
            #expect(model.status == .on)
            await model.set(false)
            #expect(model.status == .off)
            #expect(model.failure == nil)
        }

        @Test func needingApprovalIsNotAFailure() async {
            let items = FakeLoginItems(registered: .requiresApproval)
            let model = LoginItemModel(service: items)
            await model.refresh()
            await model.set(true)
            #expect(model.status == .requiresApproval)
            #expect(model.isRequested)
            #expect(model.failure == nil)
            // The person approves it in System Settings and comes back.
            await items.set(.on)
            await model.refresh()
            #expect(model.status == .on)
        }

        @Test func failuresAreReported() async {
            let off = LoginItemModel(service: FakeLoginItems(registered: nil))
            await off.refresh()
            await off.set(true)
            #expect(off.status == .off)
            #expect(off.failure != nil)

            let on = LoginItemModel(service: FakeLoginItems(.on, canUnregister: false))
            await on.refresh()
            await on.set(false)
            #expect(on.status == .on)
            #expect(on.failure != nil)
        }

        @Test func theFirstLaunchTurnsItOnOnce() async throws {
            let suite = "dev.abdeen.calendar.tests.login"
            let defaults = try #require(UserDefaults(suiteName: suite))
            defaults.removePersistentDomain(forName: suite)
            defer { defaults.removePersistentDomain(forName: suite) }

            // A refusal is tried again at the next launch.
            await LoginItem.turnOnOnce(service: FakeLoginItems(registered: nil), defaults: defaults)
            #expect(!defaults.bool(forKey: LoginItem.turnedOnKey))

            let items = FakeLoginItems()
            await LoginItem.turnOnOnce(service: items, defaults: defaults)
            #expect(await items.current == .on)
            // The person turns it off, and it stays off.
            await items.set(.off)
            await LoginItem.turnOnOnce(service: items, defaults: defaults)
            #expect(await items.current == .off)
            #expect(await items.registrations == 1)
        }

        @Test func testsNeverGetTheRealService() {
            #expect(LoginItem.service() is InertLoginItemService)
        }
    }
#endif
