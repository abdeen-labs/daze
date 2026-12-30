#if os(macOS)
    import Foundation
    import ServiceManagement

    /// Whether macOS opens Daze at login.
    nonisolated enum LoginItemStatus: Equatable, Sendable {
        case off
        case on
        /// Registered by the app, but disabled in System Settings.
        case requiresApproval
    }

    /// The system's list of login items, as far as Daze is concerned. Tests use a fake, so
    /// they never touch this Mac's list.
    nonisolated protocol LoginItemService: Sendable {
        func status() async -> LoginItemStatus
        func register() async throws
        func unregister() async throws
        /// Shows the Login Items pane of System Settings.
        @MainActor func openSystemSettings()
    }

    /// The real login item. Its calls go to another process, so they stay off the main thread.
    nonisolated struct SystemLoginItemService: LoginItemService {
        @concurrent func status() async -> LoginItemStatus {
            switch SMAppService.mainApp.status {
            case .enabled: .on
            case .requiresApproval: .requiresApproval
            // An app that was never registered can report either of these.
            case .notRegistered, .notFound: .off
            @unknown default: .off
            }
        }

        @concurrent func register() async throws {
            try SMAppService.mainApp.register()
        }

        @concurrent func unregister() async throws {
            try await SMAppService.mainApp.unregister()
        }

        @MainActor func openSystemSettings() {
            SMAppService.openSystemSettingsLoginItems()
        }
    }

    #if DEBUG
        /// Stands in for the system while Daze runs on sample data or hosts tests, so neither
        /// can change what opens at login.
        actor InertLoginItemService: LoginItemService {
            private var current = LoginItemStatus.off

            func status() -> LoginItemStatus { current }
            func register() { current = .on }
            func unregister() { current = .off }
            @MainActor func openSystemSettings() {}
        }
    #endif

    /// The “Open at Login” setting.
    @Observable
    final class LoginItemModel {
        /// Nil until the system has answered.
        private(set) var status: LoginItemStatus?
        private(set) var isChanging = false
        /// Why the last change failed.
        private(set) var failure: LocalizedStringResource?
        @ObservationIgnored private let service: any LoginItemService

        init(service: any LoginItemService = LoginItem.service()) {
            self.service = service
        }

        /// Whether the user requested opening at login, even if System Settings still blocks it.
        var isRequested: Bool { status == .on || status == .requiresApproval }

        /// Reads the status again. It can change in System Settings while Daze runs.
        func refresh() async {
            guard !isChanging else { return }
            let current = await service.status()
            if current != status { failure = nil }
            status = current
        }

        func set(_ requested: Bool) async {
            guard !isChanging, requested != isRequested else { return }
            isChanging = true
            failure = nil
            var failed = false
            do {
                if requested { try await service.register() } else { try await service.unregister() }
            } catch {
                failed = true
            }
            status = await service.status()
            isChanging = false
            // Registering also throws when approval is needed or nothing had to change, and
            // then the status says so.
            if failed, requested != isRequested {
                failure =
                    requested
                    ? "Couldn’t enable Open at Login. Change this in System Settings."
                    : "Couldn’t disable Open at Login. Change this in System Settings."
            }
        }

        func openSystemSettings() {
            service.openSystemSettings()
        }
    }

    enum LoginItem {
        static func service() -> any LoginItemService {
            #if DEBUG
                if EngineBootstrap.isHostingTests || UserDefaults.standard.bool(forKey: "DazeSampleData")
                {
                    return InertLoginItemService()
                }
            #endif
            return SystemLoginItemService()
        }

        /// Enables “Open at Login” once on first launch of a release build so alerts continue
        /// working. Subsequent launches preserve the user's choice. No-op in debug builds.
        static func turnOnAtFirstLaunch() async {
            #if !DEBUG
                await turnOnOnce(service: SystemLoginItemService(), defaults: .standard)
            #endif
        }

        /// If the system refuses, the next launch tries again.
        static func turnOnOnce(service: any LoginItemService, defaults: UserDefaults) async {
            guard !defaults.bool(forKey: turnedOnKey) else { return }
            if await service.status() == .off {
                try? await service.register()
                guard await service.status() != .off else { return }
            }
            defaults.set(true, forKey: turnedOnKey)
        }

        static let turnedOnKey = "TurnedOnLoginItem"
    }
#endif
