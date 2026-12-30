#if os(macOS)
    import SwiftUI

    /// Keeps Daze running in the menu bar after its window closes so local alerts continue firing.
    ///
    /// Keeps the Dock icon visible when all windows are closed (preserving the app menu,
    /// Command-Tab, and Command-Q without toggling activation policy).
    final class AppDelegate: NSObject, NSApplicationDelegate {
        let mainWindow = MainWindowOpener()

        /// Owned by the delegate rather than the `App` struct so it exists before launch finishes
        /// when macOS delivers notification actions.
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
            model.appearance.applyTheme()
        }

        func applicationDidFinishLaunching(_ notification: Notification) {
            guard !EngineBootstrap.isAutomated else { return }
            ProcessInfo.processInfo.disableAutomaticTermination("Daze delivers alerts")
            // Start the model even if no window opens.
            Task { await model.start() }
            // Register as a login item on first release launch so alerts run automatically.
            Task { await LoginItem.turnOnAtFirstLaunch() }

            // Keep the window closed on login launches or background notification actions; clicking
            // a notification body opens the window via `onOpen`.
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

        /// Handles Dock icon clicks and reopening the app.
        func applicationShouldHandleReopen(
            _ sender: NSApplication, hasVisibleWindows: Bool
        ) -> Bool {
            if hasVisibleWindows || !mainWindow.canOpen { return true }
            mainWindow.open()
            return false
        }
    }

    /// Bridges SwiftUI's `openWindow` environment action (adopted from the persistent menu bar
    /// scene) so non-view code can open or activate the main window.
    final class MainWindowOpener {
        private var action: OpenWindowAction?
        /// True if `open()` was called before `adopt(_:)` supplied the SwiftUI action.
        private(set) var isRequested = false

        var canOpen: Bool { action != nil }

        func adopt(_ action: OpenWindowAction) {
            self.action = action
            if isRequested { open() }
        }

        /// Opens or brings the main window to the front.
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
