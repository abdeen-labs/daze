#if os(macOS)
    import Foundation
    import Sparkle
    import os

    /// Sparkle-backed `Updater` that reports update state to `UpdateModel` instead of presenting
    /// Sparkle's default UI.
    ///
    /// Configured via `Info.plist` (daily checks, EdDSA verification via `SUPublicEDKey`, and
    /// out-of-sandbox installation).
    final class SparkleUpdater: NSObject, Updater {
        private weak var model: UpdateModel?
        /// Overrides the `Info.plist` appcast feed URL (used in debug builds).
        private let feed: String?
        private var updater: SPUUpdater?
        private var observations: [NSKeyValueObservation] = []

        init(reportingTo model: UpdateModel, feed: String? = nil) {
            self.model = model
            self.feed = feed
            super.init()
            let updater = SPUUpdater(
                hostBundle: .main, applicationBundle: .main, userDriver: self, delegate: self)
            self.updater = updater
            // Sparkle keeps `canCheckForUpdates` true during an active session but ignores check requests.
            observations = [\SPUUpdater.canCheckForUpdates, \.sessionInProgress].map {
                updater.observe($0, options: .initial) { [weak self] updater, _ in
                    // Sparkle updates both properties on the main thread.
                    MainActor.assumeIsolated {
                        self?.model?.canCheck =
                            updater.canCheckForUpdates && !updater.sessionInProgress
                    }
                }
            }
        }

        var checksAutomatically: Bool {
            get { updater?.automaticallyChecksForUpdates ?? false }
            set { updater?.automaticallyChecksForUpdates = newValue }
        }

        func start() {
            do {
                try updater?.start()
            } catch {
                Self.logger.error("Failed to start updater: \(error.localizedDescription, privacy: .public)")
            }
        }

        func check() { updater?.checkForUpdates() }

        private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "updates")
    }

    extension SparkleUpdater: SPUUpdaterDelegate {
        func feedURLString(for updater: SPUUpdater) -> String? { feed }
    }

    extension SparkleUpdater: SPUUserDriver {
        /// Unused when `SUEnableAutomaticChecks` is set in `Info.plist`.
        func show(_ request: SPUUpdatePermissionRequest) async -> SUUpdatePermissionResponse {
            SUUpdatePermissionResponse(automaticUpdateChecks: true, sendSystemProfile: false)
        }

        func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {
            model?.checking(cancel: cancellation)
        }

        func showUpdateFound(
            with item: SUAppcastItem, state: SPUUserUpdateState,
            reply: @escaping (SPUUserUpdateChoice) -> Void
        ) {
            let update = AvailableUpdate(
                version: item.displayVersionString,
                notes: ReleaseNotes(markdown: item.itemDescription ?? ""))
            model?.found(update, byUser: state.userInitiated) { reply($0.choice) }
        }

        // Release notes are embedded in the appcast feed, so separate downloads are unused.
        func showUpdateReleaseNotes(with downloadData: SPUDownloadData) {}
        func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) {}

        func showUpdateNotFoundWithError(
            _ error: any Error, acknowledgement: @escaping () -> Void
        ) {
            model?.noUpdateFound()
            acknowledgement()
        }

        func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) {
            model?.failed(error.localizedDescription)
            acknowledgement()
        }

        func showDownloadInitiated(cancellation: @escaping () -> Void) {
            model?.downloading(cancel: cancellation)
        }

        func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {
            model?.expects(bytes: expectedContentLength)
        }

        func showDownloadDidReceiveData(ofLength length: UInt64) {
            model?.received(bytes: length)
        }

        func showDownloadDidStartExtractingUpdate() {
            model?.preparing()
        }

        func showExtractionReceivedProgress(_ progress: Double) {}

        func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
            model?.readyToRelaunch { reply($0.choice) }
        }

        func showInstallingUpdate(
            withApplicationTerminated applicationTerminated: Bool,
            retryTerminatingApplication: @escaping () -> Void
        ) {
            model?.installing()
        }

        func showUpdateInstalledAndRelaunched(
            _ relaunched: Bool, acknowledgement: @escaping () -> Void
        ) {
            acknowledgement()
        }

        func dismissUpdateInstallation() {
            model?.finished()
        }
    }

    nonisolated extension UpdateAnswer {
        fileprivate var choice: SPUUserUpdateChoice {
            switch self {
            case .install: .install
            case .later: .dismiss
            }
        }
    }
#endif
