import SwiftUI

@main
struct DazeApp: App {
    #if os(macOS)
        @NSApplicationDelegateAdaptor private var delegate: AppDelegate
        private var model: AppModel { delegate.model }
    #else
        @UIApplicationDelegateAdaptor private var delegate: PhoneAppDelegate
    #endif

    var body: some Scene {
        #if os(macOS)
            Window("Daze", id: MainWindow.id) {
                MainWindow()
                    .environment(model)
            }
            .defaultLaunchBehavior(AppDelegate.isHostingTests ? .suppressed : .automatic)
            .defaultSize(width: 1240, height: 800)
            .commands { CalendarCommands(model: model) }

            Settings {
                SettingsView()
                    .environment(model)
            }

            MenuBarItem(model: model, mainWindow: delegate.mainWindow)
        #else
            WindowGroup {
                PhoneRoot(model: delegate.model)
            }
        #endif
    }
}
