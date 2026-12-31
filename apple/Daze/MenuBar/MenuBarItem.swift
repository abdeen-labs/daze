#if os(macOS)
    import SwiftUI

    /// Menu bar extra and popover configured by `MenuBarOptions`.
    struct MenuBarItem: Scene {
        let model: AppModel
        let mainWindow: MainWindowOpener

        @State private var status = MenuBarStatus()

        var body: some Scene {
            // Command-dragging the item out of the menu bar sets `isInserted` to false instead of
            // quitting the app.
            MenuBarExtra(isInserted: isInserted) {
                MenuBarPanel(status: status, mainWindow: mainWindow)
                    .environment(model)
            } label: {
                MenuBarGlyph(status: status)
                    .environment(model)
            }
            .menuBarExtraStyle(.window)
        }

        /// Suppresses the menu bar item when running inside the unit test host.
        private var isInserted: Binding<Bool> {
            guard !EngineBootstrap.isHostingTests else { return .constant(false) }
            return Bindable(model.menuBar).options.isShown
        }
    }

    /// Menu bar label view. SwiftUI keeps this view alive even when `isInserted` is false.
    private struct MenuBarGlyph: View {
        @Environment(AppModel.self) private var model

        let status: MenuBarStatus

        var body: some View {
            let label = MenuBarLabel(
                options: model.menuBar.options, occurrences: status.occurrences ?? [],
                hasCall: status.call != nil, nowMs: status.now.ms, today: model.clock.today,
                context: model.clock.context)
            Image(nsImage: label.image())
                .task(id: MenuBarStatus.Reload(model, status)) { await status.follow(model) }
                .task {
                    let changes = NotificationCenter.default.notifications(
                        named: .NSSystemClockDidChange
                    )
                    .map { _ in }
                    for await _ in changes { status.requests += 1 }
                }
        }
    }
#endif
