#if os(macOS)
    import Foundation
    import ServiceManagement

    /// Registration state of Daze's macOS login item.
    nonisolated enum LoginItemStatus: Equatable, Sendable {
        case off
        case on
        /// Registered by the app, but disabled in System Settings.
        case requiresApproval
    }

    /// Abstraction over macOS login item management so tests avoid modifying system state.
    nonisolated protocol LoginItemService: Sendable {
        func status() async -> LoginItemStatus
        func register() async throws
        func unregister() async throws
        /// Opens the Login Items pane in System Settings.
        @MainActor func openSystemSettings()
    }

    /// Production `SMAppService` wrapper; runs IPC calls off the main thread.
    nonisolated struct SystemLoginItemService: LoginItemService {
        @concurrent func status() async -> LoginItemStatus {
            switch SMAppService.mainApp.status {
            case .enabled: .on
            case .requiresApproval: .requiresApproval
            // Unregistered apps can report either `.notRegistered` or `.notFound`.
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
        /// No-op implementation used in isolated launches (`EngineBootstrap.isIsolated`) to avoid
        /// modifying system login items.
        actor InertLoginItemService: LoginItemService {
            private var current = LoginItemStatus.off

            func status() -> LoginItemStatus { current }
            func register() { current = .on }
            func unregister() { current = .off }
            @MainActor func openSystemSettings() {}
        }
    #endif

    /// View model for the "Open at Login" preference.
    @Observable
    final class LoginItemModel {
        /// Current status, or nil until the initial query completes.
        private(set) var status: LoginItemStatus?
        private(set) var isChanging = false
        /// Error message from the most recent registration change.
        private(set) var failure: LocalizedStringResource?
        @ObservationIgnored private let service: any LoginItemService

        init(service: any LoginItemService = LoginItem.service()) {
            self.service = service
        }

        /// Whether the user requested opening at login, even if System Settings still blocks it.
        var isRequested: Bool { status == .on || status == .requiresApproval }

        /// Refreshes status, which may have changed externally in System Settings.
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
            // `register()` also throws when approval is required or already registered; re-check status.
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
                if EngineBootstrap.isIsolated { return InertLoginItemService() }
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

        /// Registers the login item once, retrying on future launches if registration fails.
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
