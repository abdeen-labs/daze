import SwiftUI

@main
struct DazeApp: App {
    #if os(macOS)
        @NSApplicationDelegateAdaptor private var delegate: AppDelegate
        @Environment(\.openWindow) private var openWindow
        private var model: AppModel { delegate.model }
    #else
        @UIApplicationDelegateAdaptor private var delegate: PhoneAppDelegate
    #endif

    init() {
        EngineBootstrap.quitUnlessLaunchedForUse()
    }

    var body: some Scene {
        #if os(macOS)
            Window("Daze", id: MainWindow.id) {
                MainWindow()
                    .environment(model)
            }
            .defaultLaunchBehavior(EngineBootstrap.isHostingTests ? .suppressed : .automatic)
            .windowStyle(.hiddenTitleBar)
            .defaultSize(width: 1360, height: 880)
            .commands { CalendarCommands(model: model) }
            // Runs at launch even when no window opens.
            .onChange(of: 0, initial: true) {
                delegate.mainWindow.adopt { [openWindow] in
                    openWindow(id: MainWindow.id)
                    NSApp.activate()
                }
            }

            // Use a Window scene instead of Settings so the custom hidden title bar applies.
            Window("Settings", id: SettingsView.id) {
                SettingsView()
                    .environment(model)
            }
            .windowStyle(.hiddenTitleBar)
            .windowResizability(.contentSize)
            .defaultLaunchBehavior(.suppressed)
            .restorationBehavior(.disabled)
            .commandsRemoved()

            MenuBarItem(model: model, mainWindow: delegate.mainWindow)
        #else
            WindowGroup {
                PhoneRoot(model: delegate.model)
            }
        #endif
    }
}
