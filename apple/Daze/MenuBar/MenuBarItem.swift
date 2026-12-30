#if os(macOS)
    import SwiftUI

    /// Menu bar item with the panel of upcoming events, shown and filled according to
    /// `MenuBarOptions`.
    struct MenuBarItem: Scene {
        let model: AppModel
        let mainWindow: MainWindowOpener

        @State private var status = MenuBarStatus()

        var body: some Scene {
            // Dragging the item out of the menu bar writes false here. Without `isInserted`, that
            // would quit the app.
            MenuBarExtra(isInserted: isInserted) {
                MenuBarPanel(status: status, mainWindow: mainWindow)
                    .environment(model)
            } label: {
                MenuBarGlyph(status: status)
                    .environment(model)
            }
            .menuBarExtraStyle(.window)
        }

        /// Unit tests run inside the app and keep the item out of the menu bar.
        private var isInserted: Binding<Bool> {
            guard !AppDelegate.isHostingTests else { return .constant(false) }
            return Bindable(model.menuBar).options.isShown
        }
    }

    /// The item itself. SwiftUI keeps this view alive while the item is out of the menu bar.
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
