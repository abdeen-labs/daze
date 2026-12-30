#if os(macOS)
    import SwiftUI

    /// Persistent menu bar extra displaying today's date and opening the upcoming-events panel.
    struct MenuBarItem: Scene {
        let model: AppModel
        let mainWindow: MainWindowOpener

        var body: some Scene {
            // Constant true keeps the item inserted; omitting `isInserted` would let closing windows quit the app.
            MenuBarExtra(isInserted: .constant(true)) {
                MenuBarPanel(mainWindow: mainWindow)
                    .environment(model)
            } label: {
                MenuBarGlyph(mainWindow: mainWindow)
                    .environment(model)
            }
            .menuBarExtraStyle(.window)
        }
    }

    /// System calendar SF Symbol showing today's day of the month.
    private struct MenuBarGlyph: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openWindow) private var openWindow

        let mainWindow: MainWindowOpener

        var body: some View {
            let today = model.clock.today
            Image(systemName: "\(today.components.day).calendar")
                .accessibilityLabel(
                    "Daze, \(model.clock.context.format(today, model.clock.context.style.weekday(.wide).month(.wide).day()))"
                )
                .onAppear { mainWindow.adopt(openWindow) }
        }
    }
#endif
