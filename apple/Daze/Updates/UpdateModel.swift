#if os(macOS)
    import Foundation

    /// A newer version of Daze.
    nonisolated struct AvailableUpdate: Equatable, Sendable {
        let version: String
        let notes: ReleaseNotes
    }

    /// The user's answer to an update that was found or is ready to install.
    nonisolated enum UpdateAnswer: Sendable {
        case install, later
    }

    /// Finds and installs updates, reporting to an `UpdateModel`.
    protocol Updater: AnyObject {
        var checksAutomatically: Bool { get set }
        func start()
        /// Starts a check that the user asked for.
        func check()
    }

    /// The step an update is at, shown by the update pill and in Settings.
    @Observable
    final class UpdateModel {
        enum Stage: Equatable {
            case idle
            case checking
            case available
            /// Fraction downloaded, from 0 to 1.
            case downloading(Double)
            case preparing
            /// Installs when the user relaunches or quits Daze.
            case ready
            case installing
            case upToDate
            case failed(String)
        }

        private(set) var stage = Stage.idle {
            didSet { if stage != oldValue { hideResultLater() } }
        }
        /// The update being offered or installed. Nil until a check finds one.
        private(set) var update: AvailableUpdate?
        /// False while the updater can't take a request, such as during a background check.
        var canCheck = false
        var checksAutomatically = false {
            didSet { updater?.checksAutomatically = checksAutomatically }
        }

        /// Nil in builds and launches that don't update themselves.
        private var updater: (any Updater)?
        /// Set once the user chooses to update, so the check that follows doesn't ask again.
        @ObservationIgnored private var isUpdating = false
        /// The version the user closed. Background checks don't show it again until Daze restarts.
        @ObservationIgnored private var closedVersion: String?
        @ObservationIgnored private var answer: ((UpdateAnswer) -> Void)?
        @ObservationIgnored private var cancel: (() -> Void)?
        @ObservationIgnored private var expectedBytes: UInt64 = 0
        @ObservationIgnored private var receivedBytes: UInt64 = 0
        /// How long "Daze is up to date" stays on screen.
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

        /// Looks for an update. Does nothing while one is being offered or installed.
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

        /// Installs the update. An offer is answered with a new check, because it may be days old.
        func install() {
            guard canCheck, let updater else { return }
            isUpdating = true
            stage = .downloading(0)
            updater.check()
        }

        /// Quits Daze, installs the update that is ready, and opens Daze again.
        func relaunch() { reply(.install) }

        /// Stops a check or download, or hides an offer. An update that is ready still installs
        /// when Daze quits.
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

        /// Answers once; Sparkle doesn't allow a second reply.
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

        // MARK: Reports from the updater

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
            // Whole percents, since data arrives in many small pieces.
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

        /// The updater is done. An offer or a result stays on screen.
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

    // MARK: - Wording

    extension UpdateModel {
        /// One short line for the current step.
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

        /// Whether the current step's button, or a new check, would do anything.
        var canAct: Bool {
            switch stage {
            case .idle, .available, .upToDate, .failed: canCheck
            case .ready: true
            case .checking, .downloading, .preparing, .installing: false
            }
        }

        /// The button for the current step, if it has one.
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
