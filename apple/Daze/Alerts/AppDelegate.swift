#if os(macOS)
    import SwiftUI

    /// Keeps Daze running after its windows close so local alerts continue firing, with or without
    /// the menu bar item.
    ///
    /// Keeps the Dock icon visible when all windows are closed (preserving the app menu,
    /// Command-Tab, and Command-Q without toggling activation policy).
    final class AppDelegate: NSObject, NSApplicationDelegate {
        /// Active delegate instance (`NSApp.delegate` points to SwiftUI's wrapper).
        private(set) static weak var current: AppDelegate?

        let mainWindow = MainWindowOpener()

        /// Owned by the delegate rather than the `App` struct so it exists before launch finishes
        /// when macOS delivers notification actions.
        private(set) lazy var model: AppModel = {
            let model = AppModel(
                engine: EngineBootstrap.makeClient(), defaults: EngineBootstrap.defaults,
                iCloud: ICloudConnection(bridge: EngineBootstrap.systemCalendars),
                google: EngineBootstrap.makeGoogleAccounts(),
                sync: EngineBootstrap.makeSync(),
                reminders: EngineBootstrap.makeRemindersConnection())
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
            Self.current = self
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

        /// Flushes any pending debounced reminder completion updates before terminating.
        func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
            let reminders = model.reminders
            guard reminders.hasUnsavedTicks else { return .terminateNow }
            Task {
                await reminders.flush()
                sender.reply(toApplicationShouldTerminate: true)
            }
            return .terminateLater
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

    /// Bridges SwiftUI's `openWindow` action so non-view code can open or activate the main window.
    /// Adopted by `DazeApp` during scene setup before `applicationDidFinishLaunching`, regardless
    /// of whether any window or the menu bar item is visible.
    final class MainWindowOpener {
        private var action: (() -> Void)?
        /// True if `open()` has been called.
        private(set) var isRequested = false

        var canOpen: Bool { action != nil }

        func adopt(_ action: @escaping () -> Void) {
            let isWaiting = self.action == nil && isRequested
            self.action = action
            if isWaiting { open() }
        }

        /// Opens or activates the main window, or queues the request until `adopt(_:)` supplies the
        /// action.
        func open() {
            isRequested = true
            action?()
        }

        static var window: NSWindow? {
            NSApp.windows.first { $0.identifier?.rawValue.hasPrefix(MainWindow.id) ?? false }
        }
    }
#endif
