#if os(macOS)
    import Foundation

    /// Metadata for an available app update.
    nonisolated struct AvailableUpdate: Equatable, Sendable {
        let version: String
        let notes: ReleaseNotes
    }

    /// User decision for an available or staged update.
    nonisolated enum UpdateAnswer: Sendable {
        case install, later
    }

    /// Backend interface for checking and installing app updates.
    protocol Updater: AnyObject {
        var checksAutomatically: Bool { get set }
        func start()
        /// Starts a user-initiated update check.
        func check()
    }

    /// Observable state for software updates, shared by the update pill and Settings.
    @Observable
    final class UpdateModel {
        enum Stage: Equatable {
            case idle
            case checking
            case available
            /// Download progress in `0...1`.
            case downloading(Double)
            case preparing
            /// Staged and ready to install on relaunch or quit.
            case ready
            case installing
            case upToDate
            case failed(String)
        }

        private(set) var stage = Stage.idle {
            didSet { if stage != oldValue { hideResultLater() } }
        }
        /// Currently offered or active update, or `nil` if none is available.
        private(set) var update: AvailableUpdate?
        /// Whether the updater can accept a new check request.
        var canCheck = false
        var checksAutomatically = false {
            didSet { updater?.checksAutomatically = checksAutomatically }
        }

        /// Connected updater backend, or `nil` when self-updating is disabled.
        private var updater: (any Updater)?
        /// Set after the user initiates installation so the follow-up check proceeds automatically.
        @ObservationIgnored private var isUpdating = false
        /// Dismissed version suppressed from subsequent background checks during this launch.
        @ObservationIgnored private var closedVersion: String?
        @ObservationIgnored private var answer: ((UpdateAnswer) -> Void)?
        @ObservationIgnored private var cancel: (() -> Void)?
        @ObservationIgnored private var expectedBytes: UInt64 = 0
        @ObservationIgnored private var receivedBytes: UInt64 = 0
        /// Display duration for the up-to-date notice before auto-dismissing.
        @ObservationIgnored private let resultTime: Duration
        @ObservationIgnored private var hiding: Task<Void, Never>?

        init(resultTime: Duration = .seconds(4)) {
            self.resultTime = resultTime
        }

        var isAvailable: Bool { updater != nil }

        func connect(_ updater: any Updater) {
            checksAutomatically = updater.checksAutomatically
            self.updater = updater
        }

        // MARK: Commands

        func start() { updater?.start() }

        /// Starts an update check if no update flow is currently active.
        func check() {
            switch stage {
            case .idle, .upToDate, .failed: break
            default: return
            }
            guard canCheck, let updater else { return }
            update = nil
            stage = .checking
            updater.check()
        }

        /// Begins installing the update by triggering a fresh check in case the cached offer is stale.
        func install() {
            guard canCheck, let updater else { return }
            isUpdating = true
            stage = .downloading(0)
            updater.check()
        }

        /// Installs the staged update and relaunches the app.
        func relaunch() { reply(.install) }

        /// Cancels an active check or download, or dismisses the current prompt. A staged update
        /// still installs on quit.
        func close() {
            switch stage {
            case .checking, .downloading, .available, .ready, .upToDate, .failed: break
            case .idle, .preparing, .installing: return
            }
            closedVersion = update?.version
            isUpdating = false
            stage = .idle
            let cancel = cancel
            self.cancel = nil
            cancel?()
            reply(.later)
        }

        /// Invokes the pending reply closure at most once, as required by Sparkle.
        private func reply(_ choice: UpdateAnswer) {
            guard let answer else { return }
            self.answer = nil
            answer(choice)
        }

        private func hideResultLater() {
            hiding?.cancel()
            guard stage == .upToDate else { return }
            hiding = Task { [weak self, resultTime] in
                try? await Task.sleep(for: resultTime)
                if !Task.isCancelled { self?.close() }
            }
        }

        // MARK: Updater callbacks

        func checking(cancel: @escaping () -> Void) {
            self.cancel = cancel
            if !isUpdating { stage = .checking }
        }

        func found(
            _ update: AvailableUpdate, byUser: Bool, answer: (UpdateAnswer) -> Void
        ) {
            cancel = nil
            if isUpdating {
                self.update = update
                answer(.install)
                return
            }
            if byUser || update.version != closedVersion {
                self.update = update
                stage = .available
            }
            answer(.later)
        }

        func downloading(cancel: @escaping () -> Void) {
            self.cancel = cancel
            expectedBytes = 0
            receivedBytes = 0
            stage = .downloading(0)
        }

        func expects(bytes: UInt64) {
            expectedBytes = bytes
        }

        func received(bytes: UInt64) {
            receivedBytes += bytes
            guard expectedBytes > 0, case .downloading(let shown) = stage else { return }
            // Emit updates at whole-percent increments to throttle frequent data callbacks.
            let percent = min(100, receivedBytes * 100 / expectedBytes)
            let fraction = Double(percent) / 100
            if fraction != shown { stage = .downloading(fraction) }
        }

        func preparing() {
            cancel = nil
            stage = .preparing
        }

        func readyToRelaunch(answer: @escaping (UpdateAnswer) -> Void) {
            self.answer = answer
            stage = .ready
        }

        func installing() {
            stage = .installing
        }

        func noUpdateFound() {
            update = nil
            stage = .upToDate
        }

        func failed(_ message: String) {
            stage = .failed(message)
        }

        /// Resets active session state while keeping persistent prompts and results visible.
        func finished() {
            answer = nil
            cancel = nil
            isUpdating = false
            switch stage {
            case .available, .upToDate, .failed: break
            default: stage = .idle
            }
        }
    }

    // MARK: - Presentation

    extension UpdateModel {
        /// Short status label for the current stage.
        var title: String {
            let version = update?.version ?? ""
            return switch stage {
            case .idle: ""
            case .checking: String(localized: "Checking for updates")
            case .available: String(localized: "Daze \(version) is available")
            case .downloading: String(localized: "Downloading update")
            case .preparing: String(localized: "Preparing update")
            case .ready: String(localized: "Daze \(version) is ready")
            case .installing: String(localized: "Relaunching")
            case .upToDate: String(localized: "Daze is up to date")
            case .failed:
                update == nil
                    ? String(localized: "Couldn’t check for updates")
                    : String(localized: "Couldn’t update Daze")
            }
        }

        /// Whether the primary action or a new check can be triggered in the current stage.
        var canAct: Bool {
            switch stage {
            case .idle, .available, .upToDate, .failed: canCheck
            case .ready: true
            case .checking, .downloading, .preparing, .installing: false
            }
        }

        /// Primary action button title and handler for the current stage, if applicable.
        var action: (title: String, run: () -> Void)? {
            switch stage {
            case .available: (String(localized: "Update"), install)
            case .ready: (String(localized: "Relaunch"), relaunch)
            case .failed: (String(localized: "Try again"), update == nil ? check : install)
            default: nil
            }
        }
    }
#endif
