#if os(iOS)
    import DazeFFI
    import UIKit
    import os

    /// Handles push notification and background refresh registration and delivery. Owns `model`
    /// because either event can launch Daze in the background without creating a UI scene.
    final class PhoneAppDelegate: NSObject, UIApplicationDelegate {
        private(set) lazy var model: AppModel = {
            let engine = EngineBootstrap.makeClient()
            let sync = EngineBootstrap.makeSync()
            // Only enable system push notifications for live app runs (not tests, previews, or
            // sample data).
            let pushes =
                Self.isRealRun
                ? PushedAlerts(
                    engine: engine, sync: sync,
                    center: SystemPushCenter { [weak self] in await self?.startedAlerts() },
                    environment: Self.pushEnvironment)
                : nil
            return AppModel(
                engine: engine, iCloud: ICloudConnection(bridge: EngineBootstrap.systemCalendars),
                google: EngineBootstrap.makeGoogleAccounts(), sync: sync, pushes: pushes,
                reminders: EngineBootstrap.makeRemindersConnection())
        }()
        /// Nil in tests, previews, and sample data.
        private(set) var refresh: BackgroundRefresh?
        /// Background task assertion preventing iOS from suspending the app before the refresh
        /// request finishes submitting.
        private var hold = UIBackgroundTaskIdentifier.invalid

        func application(
            _ application: UIApplication,
            didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
        ) -> Bool {
            _ = model
            guard !EngineBootstrap.isAutomated else { return true }
            // Does not prompt the user; the APNs token can change across launches.
            if Self.isRealRun {
                application.registerForRemoteNotifications()
                startRefreshing()
            }
            Task { await model.start() }
            return true
        }

        // MARK: Background refresh

        private func startRefreshing() {
            let refresh = BackgroundRefresh(scheduler: SystemRefreshScheduler()) {
                [weak self] in await self?.model.refreshInBackground() ?? false
            }
            refresh.register()
            self.refresh = refresh
            NotificationCenter.default.addObserver(
                self, selector: #selector(enteredBackground),
                name: UIApplication.didEnterBackgroundNotification, object: nil)
        }

        @objc private func enteredBackground() {
            letGo()
            hold = UIApplication.shared.beginBackgroundTask { [weak self] in self?.letGo() }
            Task {
                await refresh?.schedule()
                letGo()
            }
        }

        private func letGo() {
            guard hold != .invalid else { return }
            UIApplication.shared.endBackgroundTask(hold)
            hold = .invalid
        }

        // MARK: Pushes

        func application(
            _ application: UIApplication,
            didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
        ) {
            Task { await model.pushes?.received(token: deviceToken) }
        }

        func application(
            _ application: UIApplication,
            didFailToRegisterForRemoteNotificationsWithError error: any Error
        ) {
            Logger(subsystem: "dev.abdeen.calendar", category: "push")
                .error("No push token: \(error, privacy: .private)")
        }

        /// Handles silent background pushes indicating an alert was dismissed or updated on
        /// another device.
        func application(
            _ application: UIApplication, didReceiveRemoteNotification userInfo: [AnyHashable: Any]
        ) async -> UIBackgroundFetchResult {
            guard let push = PushPayload(userInfo: userInfo) else { return .noData }
            return await startedAlerts()?.received(push) == true ? .newData : .failed
        }

        /// Ensures the engine is initialized before delivering a push payload.
        private func startedAlerts() async -> PushedAlerts? {
            await model.start()
            return model.pushes
        }

        /// True for normal app launches (excluding tests, previews, and sample data mode).
        private static var isRealRun: Bool {
            #if DEBUG
                !EngineBootstrap.isAutomated
                    && !UserDefaults.standard.bool(forKey: "DazeSampleData")
            #else
                true
            #endif
        }

        /// APNs environment from `DAZE_PUSH_ENVIRONMENT` (must match the app entitlement).
        private static var pushEnvironment: PushEnvironmentView {
            let name = Bundle.main.object(forInfoDictionaryKey: "DazePushEnvironment") as? String
            return name == "production" ? .production : .development
        }
    }
#endif
