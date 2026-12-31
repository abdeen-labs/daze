#if os(macOS)
    import Foundation
    import Sparkle
    import os

    /// Runs Sparkle with Daze's update pill instead of Sparkle's windows.
    ///
    /// Sparkle checks once a day, verifies the appcast and the update against `SUPublicEDKey`, and
    /// installs from outside the sandbox. `Info.plist` holds its settings.
    final class SparkleUpdater: NSObject, Updater {
        private weak var model: UpdateModel?
        /// Replaces the feed in `Info.plist`; only debug builds set it.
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
            // Sparkle also allows a check while it shows an update, but ignores the request.
            observations = [\SPUUpdater.canCheckForUpdates, \.sessionInProgress].map {
                updater.observe($0, options: .initial) { [weak self] updater, _ in
                    // Sparkle changes both on the main thread.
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
                Self.logger.error("Updates are off: \(error.localizedDescription, privacy: .public)")
            }
        }

        func check() { updater?.checkForUpdates() }

        private static let logger = Logger(subsystem: "dev.abdeen.calendar", category: "updates")
    }

    extension SparkleUpdater: SPUUpdaterDelegate {
        func feedURLString(for updater: SPUUpdater) -> String? { feed }
    }

    extension SparkleUpdater: SPUUserDriver {
        /// Not called, because `Info.plist` sets `SUEnableAutomaticChecks`.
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

        // The appcast embeds its notes, so Sparkle never downloads them separately.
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
