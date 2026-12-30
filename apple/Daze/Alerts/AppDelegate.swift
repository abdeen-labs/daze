#if os(macOS)
    import SwiftUI

    /// Keeps Daze running in the menu bar after its window closes, because it delivers its own
    /// alerts, and starts it whether or not a window opens.
    ///
    /// The Dock icon stays while no window is open, as in other Mac calendars with a menu bar
    /// item. It shows that Daze is running, so that its alerts come, and keeps the app menu,
    /// Command-Tab and Command-Q working. It also avoids switching the activation policy,
    /// which takes the focus and the menus away for a moment.
    final class AppDelegate: NSObject, NSApplicationDelegate {
        let mainWindow = MainWindowOpener()

        /// The model lives here rather than in the `App` so that it exists before launching
        /// finishes, which is when the system hands over the answer to a notification.
        private(set) lazy var model: AppModel = {
            let model = AppModel(
                engine: EngineBootstrap.makeClient(),
                iCloud: ICloudConnection(bridge: EngineBootstrap.systemCalendars),
                google: EngineBootstrap.makeGoogleAccounts(),
                sync: EngineBootstrap.makeSync())
            model.alerts.onOpen = { [weak model, mainWindow] target in
                mainWindow.open()
                if let target {
                    model?.show(eventID: target.eventID, key: target.key, startMs: target.startMs)
                }
            }
            return model
        }()

        static var isHostingTests: Bool {
            #if DEBUG
                EngineBootstrap.isHostingTests
            #else
                false
            #endif
        }

        func applicationWillFinishLaunching(_ notification: Notification) {
            // Keep unit tests from opening a window or taking the focus.
            if Self.isHostingTests { NSApp.setActivationPolicy(.prohibited) }
            _ = model
        }

        func applicationDidFinishLaunching(_ notification: Notification) {
            guard !EngineBootstrap.isAutomated else { return }
            ProcessInfo.processInfo.disableAutomaticTermination("Daze delivers alerts")
            // The window starts the model too, but there may not be one.
            Task { await model.start() }
            // The spec has Daze open at login so alerts arrive without anyone starting it.
            // This does nothing in debug builds, and only acts once.
            Task { await LoginItem.turnOnAtFirstLaunch() }

            // Nobody asked to see the calendar when Daze opened at login, or was launched by a
            // button on a notification. A click on the notification itself opens the window.
            let isQuiet =
                Self.isLoginLaunch
                || notification.userInfo?[NSApplication.launchUserNotificationUserInfoKey] != nil
            if isQuiet, !mainWindow.isRequested { MainWindowOpener.window?.close() }
        }

        private static var isLoginLaunch: Bool {
            let event = NSAppleEventManager.shared().currentAppleEvent
            return event?.eventID == AEEventID(kAEOpenApplication)
                && event?.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))?.enumCodeValue
                    == OSType(keyAELaunchedAsLogInItem)
        }

        func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
            false
        }

        /// A click on the Dock icon, or opening the app again.
        func applicationShouldHandleReopen(
            _ sender: NSApplication, hasVisibleWindows: Bool
        ) -> Bool {
            if hasVisibleWindows || !mainWindow.canOpen { return true }
            mainWindow.open()
            return false
        }
    }

    /// Opens the main window from code that isn't a view. SwiftUI only opens windows through
    /// an environment action, so the menu bar item, which is always there, lends its own.
    final class MainWindowOpener {
        private var action: OpenWindowAction?
        /// The window was asked for before it could be opened.
        private(set) var isRequested = false

        var canOpen: Bool { action != nil }

        func adopt(_ action: OpenWindowAction) {
            self.action = action
            if isRequested { open() }
        }

        /// Brings the one main window to the front, opening it if it is closed.
        func open() {
            guard let action else {
                isRequested = true
                return
            }
            isRequested = false
            action(id: MainWindow.id)
            NSApp.activate()
        }

        static var window: NSWindow? {
            NSApp.windows.first { $0.identifier?.rawValue.hasPrefix(MainWindow.id) ?? false }
        }
    }
#endif
