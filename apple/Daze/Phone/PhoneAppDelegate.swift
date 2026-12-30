#if os(iOS)
    import DazeFFI
    import UIKit
    import os

    /// Registers for pushes and receives them. It owns the model, because a push can launch
    /// Daze in the background, without a scene.
    final class PhoneAppDelegate: NSObject, UIApplicationDelegate {
        private(set) lazy var model: AppModel = {
            let engine = EngineBootstrap.makeClient()
            let sync = EngineBootstrap.makeSync()
            // Only a real run has to do with the system's notifications.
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

        func application(
            _ application: UIApplication,
            didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
        ) -> Bool {
            _ = model
            guard !EngineBootstrap.isAutomated else { return true }
            // Does not prompt the user; the APNs token can change across launches.
            if Self.isRealRun { application.registerForRemoteNotifications() }
            Task { await model.start() }
            return true
        }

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

        /// Pushes without a notification: something was dismissed elsewhere, or changed.
        func application(
            _ application: UIApplication, didReceiveRemoteNotification userInfo: [AnyHashable: Any]
        ) async -> UIBackgroundFetchResult {
            guard let push = PushPayload(userInfo: userInfo) else { return .noData }
            return await startedAlerts()?.received(push) == true ? .newData : .failed
        }

        /// The engine has to be open before it can take a push.
        private func startedAlerts() async -> PushedAlerts? {
            await model.start()
            return model.pushes
        }

        /// Not a test, a preview, or sample data.
        private static var isRealRun: Bool {
            #if DEBUG
                !EngineBootstrap.isAutomated
                    && !UserDefaults.standard.bool(forKey: "DazeSampleData")
            #else
                true
            #endif
        }

        /// The build setting `DAZE_PUSH_ENVIRONMENT`, which the entitlement has too.
        private static var pushEnvironment: PushEnvironmentView {
            let name = Bundle.main.object(forInfoDictionaryKey: "DazePushEnvironment") as? String
            return name == "production" ? .production : .development
        }
    }
#endif
